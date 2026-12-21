// SPDX-License-Identifier: MIT OR Apache-2.0

// The listener's own choices beyond T-4.3's acceptance tests
// (tests/acceptance/t4-3-navigation.spec.ts).

import { afterEach, describe, expect, it, vi } from "vitest";

import type { NavigationDetails, NavigationFilter, WorkerApi } from "./api";
import { NavigationGuard } from "./navigation";

const PAGE = "chrome-extension://abc/block-page/index.html";

type Listener = (details: NavigationDetails) => void;

/** A `webNavigation` and `tabs` that record what the listener does. */
function fakeApi(update: WorkerApi["tabs"]["update"]) {
  const listeners: Listener[] = [];
  const filters: NavigationFilter[] = [];
  const event = {
    addListener: (listener: Listener, filter: NavigationFilter) => {
      listeners.push(listener);
      filters.push(filter);
    },
  };
  const api: Pick<WorkerApi, "webNavigation" | "tabs"> = {
    webNavigation: {
      onBeforeNavigate: event,
      onCommitted: event,
      onHistoryStateUpdated: event,
      onReferenceFragmentUpdated: event,
    },
    tabs: { update },
  };
  /** One navigation, as onHistoryStateUpdated (the third event) tells it. */
  const fire = (url: string, frameId = 0) => {
    listeners[2]?.({ tabId: 7, frameId, url });
  };
  return { api, filters, fire };
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("NavigationGuard", () => {
  it("listens to the four events, for http(s) pages only", () => {
    const { api, filters } = fakeApi(() => Promise.resolve());

    new NavigationGuard(api, PAGE);

    expect(filters).toEqual(
      Array(4).fill({ url: [{ schemes: ["http", "https"] }] }),
    );
  });

  it("sends a blocked top frame to the block page, naming scheme and host", () => {
    const update = vi.fn(() => Promise.resolve());
    const { api, fire } = fakeApi(update);
    const guard = new NavigationGuard(api, PAGE);
    guard.enforce({ sitePatterns: ["reddit.com"], exceptions: [] });

    fire("https://u:p@old.reddit.com:444/r/x?y#z");
    fire("https://reddit.com/", 2);
    fire("chrome-extension://abc/x");

    expect(update.mock.calls).toEqual([
      [7, { url: `${PAGE}?url=https%3A%2F%2Fold.reddit.com%3A444` }],
    ]);
  });

  it("does nothing without a list", () => {
    const update = vi.fn(() => Promise.resolve());
    const { api, fire } = fakeApi(update);
    const guard = new NavigationGuard(api, PAGE);
    guard.enforce({ sitePatterns: ["reddit.com"], exceptions: [] });
    guard.enforce(null);

    fire("https://reddit.com/");

    expect(update).not.toHaveBeenCalled();
  });

  it("survives a tab that cannot be updated", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const list = { sitePatterns: ["reddit.com"], exceptions: [] };
    const rejecting = fakeApi(() => Promise.reject(new Error("no tab")));
    const throwing = fakeApi(() => {
      throw new Error("no tab");
    });
    new NavigationGuard(rejecting.api, PAGE).enforce(list);
    new NavigationGuard(throwing.api, PAGE).enforce(list);

    expect(() => {
      rejecting.fire("https://reddit.com/");
      throwing.fire("https://reddit.com/");
    }).not.toThrow();
    await Promise.resolve();

    expect(warn).toHaveBeenCalledTimes(2);
  });
});
