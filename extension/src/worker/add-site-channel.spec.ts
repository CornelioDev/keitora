// SPDX-License-Identifier: MIT OR Apache-2.0

// The channel's own limits beyond T-6.17's acceptance tests.

import { describe, expect, it } from "vitest";

import { BLOCKLISTS, CHECK_SITE } from "../popup/add-site-state";

import { type AddSiteSource, answerAddSite } from "./add-site-channel";
import type { MessageListener } from "./api";
import type { Payload, RequestPayload } from "./protocol";

const ORIGIN = "chrome-extension://abc/";

/** Asks the channel as the popup, with `answer` in place of the service. */
async function ask(
  message: unknown,
  answer: (request: RequestPayload) => Payload | null,
): Promise<{ response: unknown; requests: RequestPayload[] }> {
  const listeners: MessageListener[] = [];
  const requests: RequestPayload[] = [];
  const source: AddSiteSource = {
    request: (payload) => {
      requests.push(payload);
      return Promise.resolve(answer(payload));
    },
    isStrict: () => false,
  };
  const runtime = {
    id: "abc",
    getURL: (path: string) => `${ORIGIN}${path}`,
    onMessage: {
      addListener: (listener: MessageListener) => {
        listeners.push(listener);
      },
    },
  } as unknown as Parameters<typeof answerAddSite>[0];
  answerAddSite(runtime, source);
  const sender = { id: "abc", url: `${ORIGIN}popup/index.html` };
  const response = await new Promise((resolve) => {
    listeners[0]?.(message, sender, resolve);
  });
  return { response, requests };
}

describe("the add-site channel", () => {
  it("stops asking for pages after every list the service can store", async () => {
    const { response, requests } = await ask(
      { type: BLOCKLISTS },
      (request) => ({
        type: "blocklists",
        items: [],
        next_offset:
          request.type === "list_blocklists" ? request.page.offset + 100 : null,
      }),
    );

    expect(response).toEqual({ type: BLOCKLISTS, lists: null });
    expect(requests).toHaveLength(10);
  });

  it("never says that a list it can't read whole takes the site", async () => {
    const { response } = await ask(
      { type: CHECK_SITE, blocklistId: "work", site: "news.example" },
      () => ({
        type: "blocklist",
        blocklist: {
          id: "work",
          targets: [{ kind: "category", name: "news" }],
          exceptions: [],
          block_during_breaks: false,
        },
      }),
    );

    expect(response).toEqual({ type: CHECK_SITE, result: "failed" });
  });
});
