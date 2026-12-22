// SPDX-License-Identifier: MIT OR Apache-2.0

// The listener's own choices beyond T-4.3's acceptance tests
// (tests/acceptance/t4-3-navigation.spec.ts).

import { afterEach, describe, expect, it, vi } from "vitest";

import type {
  NavigationDetails,
  NavigationFilter,
  Tab,
  WorkerApi,
} from "./api";
import { NavigationGuard, blockPageAddress } from "./navigation";

const PAGE = "chrome-extension://abc/block-page/index.html";

type Listener = (details: NavigationDetails) => void;

/** A `webNavigation` and `tabs` that record what the listener does. */
function fakeApi(
  update: WorkerApi["tabs"]["update"],
  query: WorkerApi["tabs"]["query"] = () => Promise.resolve([]),
) {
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
    tabs: { query, update },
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
      [7, { url: `${PAGE}?url=https://old.reddit.com:444` }],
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

  it("sweeps open tabs only when it is handed another list", async () => {
    const update = vi.fn(() => Promise.resolve());
    const query = vi.fn(() =>
      Promise.resolve<Tab[]>([{ id: 1, url: "https://reddit.com/" }]),
    );
    const { api } = fakeApi(update, query);
    const guard = new NavigationGuard(api, PAGE);
    const list = { sitePatterns: ["reddit.com"], exceptions: [] };

    guard.enforce(null);
    guard.enforce(list);
    guard.enforce(list);
    await vi.waitFor(() => {
      expect(update).toHaveBeenCalledOnce();
    });

    expect(query.mock.calls).toEqual([[{}]]);
    expect(update.mock.calls).toEqual([
      [1, { url: `${PAGE}?url=https://reddit.com` }],
    ]);
  });

  it("skips tabs with no id or no address", async () => {
    const update = vi.fn(() => Promise.resolve());
    const tabs: Tab[] = [
      { url: "https://reddit.com/" },
      { id: 2 },
      { id: 3, url: "https://reddit.com/x" },
    ];
    const { api } = fakeApi(update, () => Promise.resolve(tabs));

    new NavigationGuard(api, PAGE).enforce({
      sitePatterns: ["reddit.com"],
      exceptions: [],
    });
    await vi.waitFor(() => {
      expect(update).toHaveBeenCalledOnce();
    });

    expect(update.mock.calls).toEqual([
      [3, { url: `${PAGE}?url=https://reddit.com` }],
    ]);
  });

  it("drops a sweep a newer list overtakes", async () => {
    const update = vi.fn(() => Promise.resolve());
    const answers: ((tabs: Tab[]) => void)[] = [];
    const { api } = fakeApi(
      update,
      () =>
        new Promise<Tab[]>((resolve) => {
          answers.push(resolve);
        }),
    );
    const guard = new NavigationGuard(api, PAGE);
    const list = { sitePatterns: ["reddit.com"], exceptions: [] };
    const tabs = [{ id: 1, url: "https://reddit.com/" }];

    // The same list again after a pause in blocking: two sweeps start, and
    // only the second may act, or the tab would be sent away twice.
    guard.enforce(list);
    guard.enforce(null);
    guard.enforce(list);
    for (const answer of answers) {
      answer(tabs);
    }
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(answers).toHaveLength(2);
    expect(update).toHaveBeenCalledOnce();
  });

  it("survives a tab query that rejects or throws", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const list = { sitePatterns: ["reddit.com"], exceptions: [] };
    const update = () => Promise.resolve();
    const rejecting = fakeApi(update, () => Promise.reject(new Error("no")));
    const throwing = fakeApi(update, () => {
      throw new Error("no");
    });

    expect(() => {
      new NavigationGuard(rejecting.api, PAGE).enforce(list);
      new NavigationGuard(throwing.api, PAGE).enforce(list);
    }).not.toThrow();
    await vi.waitFor(() => {
      expect(warn).toHaveBeenCalledTimes(2);
    });
  });
});

describe("blockPageAddress", () => {
  it("names scheme and host with port, as the request rules redirect", () => {
    expect(blockPageAddress(PAGE, new URL("http://u:p@[::1]:8080/a?b#c"))).toBe(
      `${PAGE}?url=http://[::1]:8080`,
    );
    expect(blockPageAddress(PAGE, new URL("https://Bücher.example:443/"))).toBe(
      `${PAGE}?url=https://xn--bcher-kva.example`,
    );
  });
});
