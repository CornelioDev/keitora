// SPDX-License-Identifier: MIT OR Apache-2.0

// The popup of the extension's icon (T-6.16): the phase, the cycle, the time
// left and whether the session is paused, or that there is no session or that
// Keitora can't be reached.
//
// The popup is an untrusted client (AGENTS.md), and it only reads: it asks the
// service worker for the session when it opens and every second, counts down on
// its own in between, and has no controls. Everything it shows is written with
// `textContent`.

import { formatClock, remainingAt } from "../block-page/block-state";
import {
  type ChromeApi,
  PHASE_KEYS,
  chromeApi,
  fill,
  show,
  whenReady,
} from "../block-page/page";

import {
  SESSION,
  type SessionStatus,
  type SessionView,
  parseSessionMessage,
} from "./session-state";

/** How often the popup asks again and redraws the clock. */
const TICK_MS = 1000;

/**
 * After how many ticks in a row without an answer that tells something the
 * popup says that Keitora can't be reached.
 */
const PATIENCE_TICKS = 3;

/** The message that says why there is no session to show. */
const NO_SESSION_KEYS: Record<
  Exclude<SessionStatus["status"], "session">,
  string
> = {
  connecting: "popupConnecting",
  idle: "popupIdle",
  unreachable: "popupUnreachable",
};

/** The popup, which redraws itself on every answer and every second. */
class Popup {
  private current: SessionStatus = { status: "connecting" };
  /** Ticks since the last answer that told something. */
  private silentTicks = 0;

  constructor(private readonly api: ChromeApi) {}

  /** Puts the popup in place and starts following the session. */
  start(): void {
    const name = this.message("extensionName");
    document.documentElement.lang = this.api.i18n.getUILanguage();
    document.title = name;
    fill("name", name);

    // Nothing is drawn until the first answer or the first tick: the answer
    // normally comes at once, and "connecting" would only flash.
    void this.ask();
    window.setInterval(() => {
      this.tick();
    }, TICK_MS);
  }

  private tick(): void {
    this.silentTicks += 1;
    if (this.silentTicks >= PATIENCE_TICKS) {
      this.current = { status: "unreachable" };
    }
    this.render();
    void this.ask();
  }

  /**
   * Asks the service worker for the session. An answer that tells nothing
   * ("connecting", or one that breaks the contract), or none, leaves what is
   * shown until {@link PATIENCE_TICKS} run out.
   */
  private async ask(): Promise<void> {
    let answer: unknown;
    try {
      answer = await this.api.runtime.sendMessage({ type: SESSION });
    } catch {
      // No receiving end, or the extension is gone.
      return;
    }
    const status = parseSessionMessage(answer);
    if (status !== null && status.status !== "connecting") {
      this.current = status;
      this.silentTicks = 0;
    }
    this.render();
  }

  private render(): void {
    const { current } = this;
    const session = current.status === "session" ? current.session : null;

    show("time", session !== null);
    show("session", session !== null);
    show("message", session === null);
    fill(
      "message",
      current.status === "session"
        ? ""
        : this.message(NO_SESSION_KEYS[current.status]),
    );
    if (session !== null) {
      this.renderSession(session);
    }
  }

  private renderSession(session: SessionView): void {
    const { phase, cycle, cycles, paused } = session;

    fill("clock", formatClock(remainingAt(session, Date.now())));
    fill("remaining-label", this.message("blockPageRemaining"));
    fill("phase", this.message(PHASE_KEYS[phase]));
    show("cycle", cycles !== null);
    fill(
      "cycle",
      cycles === null
        ? ""
        : this.message("blockPageCycle", [String(cycle), String(cycles)]),
    );
    show("paused", paused);
    fill("paused", paused ? this.message("popupPaused") : "");
  }

  private message(key: string, substitutions: string[] = []): string {
    return this.api.i18n.getMessage(key, substitutions);
  }
}

whenReady(() => {
  const api = chromeApi();
  if (api !== null) {
    new Popup(api).start();
  }
});
