// SPDX-License-Identifier: MIT OR Apache-2.0

// The page a blocked tab lands on. It names the site, shows what is left of
// the current phase and, in a strict session, says until when the block cannot
// be lifted.
//
// When the service worker says that nothing blocks the site any more, the page
// opens in its place the address that was blocked, or the site's home page if
// the worker doesn't know that address (T-6.13). Where it can't, in a frame or
// with no site to open, it says so instead.
//
// The page is an untrusted client (AGENTS.md): it only asks the service worker
// for the session's state and follows it. It offers no way to skip, pause, stop
// or unblock anything, and it never turns data from outside into markup: every
// string it shows is written with `textContent`.
//
// The page cannot reach the service itself. The service worker, which T-4.2
// implements, answers `{ type: "keitora:block-state", state }` to the request
// below and pushes the same message whenever the state changes. Only the
// answer may carry `returnTo`, the address that was blocked in this tab.

import {
  BLOCK_STATE,
  type BlockState,
  type NoStateReason,
  type Phase,
  blockedHost,
  blockedSite,
  formatClock,
  formatTimeOfDay,
  isFromServiceWorker,
  isStateMessage,
  isUnblocked,
  parseReason,
  parseState,
  remainingAt,
  returnAddress,
} from "./block-state";

/** How often the page redraws the clock while it is open. */
const TICK_MS = 1000;

/**
 * How long after it opens the page still waits for its own answer, which may
 * carry the exact address, before a push alone makes it leave.
 */
const ANSWER_WAIT_MS = 1000;

/** The message that names each phase. */
const PHASE_KEYS: Record<Phase, string> = {
  focus: "blockPagePhaseFocus",
  short_break: "blockPagePhaseShortBreak",
  long_break: "blockPagePhaseLongBreak",
};

/**
 * What the page says when there is no state to show, by the reason the
 * worker gave (T-4.6, #252); without one it knows, `blockPageNoData`.
 */
const NO_STATE_KEYS: Record<NoStateReason, string> = {
  idle: "blockPageIdle",
  break: "blockPageBreak",
  unreachable: "blockPageUnreachable",
};

/** The `chrome` APIs the page uses, which is as little as it needs. */
interface ChromeApi {
  runtime: {
    /** The extension's own ID, which its service worker's messages carry. */
    id: string;
    sendMessage(message: unknown): Promise<unknown>;
    onMessage: {
      addListener(listener: (message: unknown, sender: unknown) => void): void;
    };
  };
  i18n: {
    getMessage(key: string, substitutions: string[]): string;
    getUILanguage(): string;
  };
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

/**
 * The `chrome` APIs, or `null` when the page runs outside an extension. It can
 * show nothing useful then, because even its own text comes from `chrome.i18n`.
 */
function chromeApi(): ChromeApi | null {
  const candidate = (globalThis as { chrome?: unknown }).chrome;
  if (!isRecord(candidate)) {
    return null;
  }
  const { runtime, i18n } = candidate;
  if (!isRecord(runtime) || !isRecord(i18n)) {
    return null;
  }
  const { onMessage } = runtime;
  if (
    typeof runtime.id !== "string" ||
    typeof runtime.sendMessage !== "function" ||
    !isRecord(onMessage) ||
    typeof onMessage.addListener !== "function" ||
    typeof i18n.getMessage !== "function" ||
    typeof i18n.getUILanguage !== "function"
  ) {
    return null;
  }
  // The shape was just checked member by member. The cast is needed because
  // the extension declares no ambient browser types, so `chrome` is `unknown`.
  return candidate as unknown as ChromeApi;
}

/** Writes a slot's text. Data from outside arrives as text, never as markup. */
function fill(id: string, text: string): void {
  const slot = document.getElementById(id);
  if (slot !== null) {
    slot.textContent = text;
  }
}

/** Shows or hides a part of the page. */
function show(id: string, visible: boolean): void {
  document.getElementById(id)?.toggleAttribute("hidden", !visible);
}

/** The page, which redraws itself whenever the state or the clock changes. */
class BlockPage {
  private state: BlockState | null = null;
  /** Why there is no state, when the worker said so. */
  private reason: NoStateReason | null = null;
  private answered = false;
  /** The exact address to go back to, when the worker's answer gave it. */
  private returnTo: string | null = null;
  /** Whether that answer may still come, so that leaving waits for it. */
  private waiting = true;
  /** Whether the page already opened the site, which it does only once. */
  private left = false;

  constructor(
    private readonly api: ChromeApi,
    private readonly host: string | null,
    /** The site's home page, if the page's address names a site. */
    private readonly site: string | null,
    private readonly language: string,
  ) {}

  /** Puts the page in place and starts following the session's state. */
  start(): void {
    document.documentElement.lang = this.language;
    document.title = this.message("blockPageTitle");

    // Chrome delivers a message from any page of the extension to every other
    // one, so the block page hears the requests of other block pages, which a
    // hostile site can open in a frame at will. Only a state from the service
    // worker counts; anything else changes nothing, not even `answered`.
    this.api.runtime.onMessage.addListener(
      (message: unknown, sender: unknown) => {
        if (
          !isFromServiceWorker(sender, this.api.runtime.id) ||
          !isStateMessage(message)
        ) {
          return;
        }
        this.take(message);
      },
    );

    // Nothing is drawn until the first answer arrives: an empty page for a
    // moment is better than saying there is no session while the answer is
    // still on its way.
    void this.ask();
    window.setTimeout(() => {
      this.stopWaiting();
    }, ANSWER_WAIT_MS);

    window.setInterval(() => {
      this.render();
    }, TICK_MS);
  }

  /**
   * Asks the service worker for the state, once, when the page opens. The
   * page then counts down on its own and waits for what the worker pushes; it
   * never asks for anything else, and asks for nothing that changes a session.
   */
  private async ask(): Promise<void> {
    const answer = await this.request();
    if (isStateMessage(answer)) {
      this.returnTo = returnAddress(answer.returnTo, this.host);
    }
    // A state pushed while the answer was on its way is the newer one; the
    // address to go back to is only in the answer.
    if (!this.answered) {
      this.take(answer);
    }
    this.stopWaiting();
  }

  /** Leaves now, if only the wait for the answer kept the page here. */
  private stopWaiting(): void {
    this.waiting = false;
    this.leaveIfUnblocked();
  }

  /**
   * Adopts what the service worker said, or anything else that came as its
   * answer, which tells nothing.
   */
  private take(message: unknown): void {
    this.answered = true;
    const valid = isStateMessage(message);
    this.state = valid ? parseState(message.state) : null;
    this.reason = valid ? parseReason(message) : null;
    this.render();
    this.leaveIfUnblocked();
  }

  /**
   * Opens the site in this tab, once, if the last message says that nothing
   * blocks: never because the page's own countdown ended, which says nothing
   * about the browser's rules. `replace` leaves no block page behind
   * for the back button. In a frame the page stays: the site around it, which
   * may be a hostile one, does not get to have it open others.
   */
  private leaveIfUnblocked(): void {
    if (!isUnblocked(this.reason) || this.waiting || this.left) {
      return;
    }
    if (this.site === null || window.top !== window) {
      return;
    }
    this.left = true;
    window.location.replace(this.returnTo ?? this.site);
  }

  /** The service worker's answer, or `null` when it does not come. */
  private async request(): Promise<unknown> {
    try {
      return await this.api.runtime.sendMessage({ type: BLOCK_STATE });
    } catch {
      // No receiving end, or the extension is gone: the page says so instead.
      return null;
    }
  }

  /** Draws every slot from the current state. */
  private render(): void {
    const state = this.state;
    const unblocked = isUnblocked(this.reason);
    const heading = this.heading(unblocked);

    fill("heading", heading);
    // The usual title and footer say that the site is blocked.
    document.title = unblocked ? heading : this.message("blockPageTitle");
    fill("footer-text", unblocked ? "" : this.message("blockPageFooter"));

    show("session", state !== null);
    show("explanation", state !== null);
    show("no-data", state === null);
    fill("no-data", state === null ? this.message(this.noStateKey()) : "");
    fill(
      "explanation",
      state === null ? "" : this.message("blockPageExplanation"),
    );

    if (state === null) {
      // Hidden text is still read by a screen reader and still found by a
      // search, so an unknown state leaves no stale text behind.
      fill("clock", "");
      fill("remaining-label", "");
      fill("phase", "");
      fill("cycle", "");
      this.fillStrictNotice("");
      return;
    }

    fill("clock", formatClock(remainingAt(state, Date.now())));
    fill("remaining-label", this.message("blockPageRemaining"));
    fill("phase", this.message(PHASE_KEYS[state.phase]));
    fill(
      "cycle",
      this.message("blockPageCycle", [
        String(state.cycle),
        String(state.cycles),
      ]),
    );
    this.fillStrictNotice(this.strictNotice(state));
  }

  /** The heading, which names the site when there is one to name. */
  private heading(unblocked: boolean): string {
    if (this.host === null) {
      return this.message(
        unblocked
          ? "blockPageHeadingUnblockedUnknownSite"
          : "blockPageHeadingUnknownSite",
      );
    }
    return this.message(
      unblocked ? "blockPageHeadingUnblocked" : "blockPageHeading",
      [this.host],
    );
  }

  /** The message that says why there is no state to show. */
  private noStateKey(): string {
    return this.reason === null
      ? "blockPageNoData"
      : NO_STATE_KEYS[this.reason];
  }

  private fillStrictNotice(text: string): void {
    fill("strict-text", text);
    show("strict-notice", text !== "");
  }

  /** What the page says about the strict lock, or `""` when there is none. */
  private strictNotice(state: BlockState): string {
    if (!state.strict) {
      return "";
    }
    const endsAt = formatTimeOfDay(state.strictEndsAt, this.language);
    return endsAt === ""
      ? this.message("blockPageStrictLocked")
      : this.message("blockPageStrictUntil", [endsAt]);
  }

  private message(key: string, substitutions: string[] = []): string {
    return this.api.i18n.getMessage(key, substitutions);
  }
}

function start(): void {
  const api = chromeApi();
  if (api === null) {
    return;
  }
  new BlockPage(
    api,
    blockedHost(window.location.search),
    blockedSite(window.location.search),
    api.i18n.getUILanguage(),
  ).start();
}

// A module script runs after the document is parsed, so the page is normally
// ready here; the check keeps it correct if it is ever loaded another way.
if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", start, { once: true });
} else {
  start();
}
