// SPDX-License-Identifier: MIT OR Apache-2.0

// The popup's part that adds the current site to a blocklist (T-6.17,
// ADR-0043): it names the site of the active tab, lets the user choose one of
// their blocklists, says whether the site can be added, and adds it.
//
// It can only add: the worker, the native messaging host and the service take
// nothing else from it, and the service decides. Only the site's host leaves
// the popup, never the address. Names and hosts are written as text.

import { BLOCK_PAGE_PATH } from "../block-page/block-state";
import { fill, show } from "../block-page/page";

import {
  ADD_SITE,
  BLOCKLISTS,
  type BlocklistName,
  CHECK_SITE,
  type SiteQuestion,
  type SiteResult,
  parseBlocklistNames,
  parseSiteResult,
} from "./add-site-state";
import type { PopupApi } from "./api";
import { siteOf } from "./site";

/** The message for each result; a site that can be added needs none. */
const RESULT_KEYS: Record<Exclude<SiteResult, "can_add">, string> = {
  added: "popupAddSiteAdded",
  already: "popupAddSiteAlready",
  excepted: "popupAddSiteExcepted",
  full: "popupAddSiteFull",
  strict: "popupAddSiteStrict",
  not_found: "popupAddSiteNotFound",
  invalid: "popupAddSiteInvalid",
  failed: "popupAddSiteFailed",
};

/** Stands for an answer that came after another question was asked. */
const LATE = Symbol("late");

/** The part of the popup that adds the site; hidden without Keitora. */
export class AddSitePanel {
  /** Whether Keitora can be reached, as the session says. */
  private reachable = false;
  /** The tab's site; `null` if it has none, `undefined` until it is known. */
  private site: string | null | undefined;
  /** The lists; `null` if they can't be read, `undefined` until they are. */
  private lists: BlocklistName[] | null | undefined;
  /** What is known of the site and the chosen list; `null` while asking. */
  private result: SiteResult | null = null;
  /** Counts the questions: an answer counts only if it is to the last one. */
  private question = 0;

  /**
   * @param select the control that chooses the blocklist.
   * @param button the control that adds the site.
   */
  constructor(
    private readonly api: PopupApi,
    private readonly select: HTMLSelectElement,
    private readonly button: HTMLButtonElement,
  ) {}

  /** Puts the part in place and finds out the tab's site. */
  start(): void {
    fill("add-site-heading", this.message("popupAddSiteHeading"));
    fill("blocklist-label", this.message("popupAddSiteList"));
    fill("add", this.message("popupAddSiteAdd"));
    this.select.addEventListener("change", () => {
      void this.ask(CHECK_SITE);
    });
    this.button.addEventListener("click", () => {
      if (this.result === "can_add") {
        void this.ask(ADD_SITE);
      }
    });
    void this.readSite();
  }

  /** Follows whether Keitora can be reached. */
  setReachable(reachable: boolean): void {
    if (reachable !== this.reachable) {
      this.reachable = reachable;
      this.render();
      void this.readLists();
    }
  }

  private async readSite(): Promise<void> {
    let address: unknown;
    try {
      const [tab] = await this.api.tabs.query({
        active: true,
        currentWindow: true,
      });
      address = tab?.url;
    } catch {
      // The tab can't be read: there is no site to add.
    }
    this.site = siteOf(address, this.api.runtime.getURL(BLOCK_PAGE_PATH));
    this.render();
    void this.readLists();
  }

  /** Reads the lists, once there is a site to add and someone to ask. */
  private async readLists(): Promise<void> {
    if (!this.reachable || typeof this.site !== "string" || this.lists) {
      return;
    }
    const answer = await this.send({ type: BLOCKLISTS });
    if (answer === LATE) {
      return;
    }
    this.lists = parseBlocklistNames(answer);
    this.select.replaceChildren(
      ...(this.lists ?? []).map(({ id, name }) => {
        const option = document.createElement("option");
        option.value = id;
        option.textContent = name;
        return option;
      }),
    );
    this.render();
    if (this.lists !== null && this.lists.length > 0) {
      await this.ask(CHECK_SITE);
    }
  }

  /** Asks about the site and the chosen list, and shows what comes of it. */
  private async ask(type: SiteQuestion): Promise<void> {
    this.result = null;
    this.render();
    const answer = await this.send({
      type,
      blocklistId: this.select.value,
      site: this.site,
    });
    if (answer !== LATE) {
      this.result = parseSiteResult(answer, type);
      this.render();
    }
  }

  /**
   * Sends a question once. Resolves with its answer, `undefined` if none
   * came, or {@link LATE} if another question was asked meanwhile.
   */
  private async send(message: Record<string, unknown>): Promise<unknown> {
    this.question += 1;
    const { question } = this;
    let answer: unknown;
    try {
      answer = await this.api.runtime.sendMessage(message);
    } catch {
      // No receiving end, or the extension is gone.
    }
    return question === this.question ? answer : LATE;
  }

  private render(): void {
    const { site, lists } = this;
    show("add-site", this.reachable && site !== undefined);
    show("site", typeof site === "string");
    fill("site", site ?? "");
    show("add-site-controls", (lists?.length ?? 0) > 0);
    this.button.disabled = this.result !== "can_add";
    fill("add-site-result", this.resultText());
  }

  private resultText(): string {
    const { site, lists, result } = this;
    if (site === null) {
      return this.message("popupAddSiteNoSite");
    }
    if (lists === null) {
      return this.message("popupAddSiteListsUnavailable");
    }
    if (lists?.length === 0) {
      return this.message("popupAddSiteNoLists");
    }
    return result === null || result === "can_add"
      ? ""
      : this.message(RESULT_KEYS[result]);
  }

  private message(key: string): string {
    return this.api.i18n.getMessage(key, []);
  }
}
