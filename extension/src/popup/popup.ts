// SPDX-License-Identifier: MIT OR Apache-2.0

// The popup of the extension's icon: the session (session.ts, T-6.16), and
// below it, the site of the tab, to add it to a blocklist (add-site.ts,
// T-6.17).
//
// The popup is an untrusted client (AGENTS.md): it talks only to the service
// worker, and the service decides everything. All it shows is written with
// `textContent`.

import { fill, whenReady } from "../block-page/page";

import { AddSitePanel } from "./add-site";
import { type PopupApi, popupApi } from "./api";
import { SessionPanel } from "./session";

/** Puts the popup in place. */
function start(api: PopupApi): void {
  const name = api.i18n.getMessage("extensionName", []);
  document.documentElement.lang = api.i18n.getUILanguage();
  document.title = name;
  fill("name", name);

  const select = document.getElementById("blocklist");
  const button = document.getElementById("add");
  let addSite: AddSitePanel | null = null;
  if (
    select instanceof HTMLSelectElement &&
    button instanceof HTMLButtonElement
  ) {
    addSite = new AddSitePanel(api, select, button);
    addSite.start();
  }
  new SessionPanel(api, (reachable) => {
    addSite?.setReachable(reachable);
  }).start();
}

whenReady(() => {
  const api = popupApi();
  if (api !== null) {
    start(api);
  }
});
