// SPDX-License-Identifier: MIT OR Apache-2.0

// The `chrome` APIs the service worker uses, declared as narrowly as it uses
// them. `startWorker` takes them as a parameter instead of reading the global
// `chrome`, so that tests can hand it a stand-in, and so that this list is the
// whole of what the worker can reach. service-worker.ts passes the real
// `chrome`, and the compiler checks there that it fits these declarations.

/** A `chrome.events.Event`, reduced to adding a listener. */
export interface ChromeEvent<Listener> {
  /** Registers `listener`; Chrome calls it on every event. */
  addListener(listener: Listener): void;
}

/** A `chrome.runtime.Port` to the native messaging host. */
export interface NativePort {
  /** Sends a message to the host; throws once the port is closed. */
  postMessage(message: unknown): void;
  /** Closes the port. The worker's own `onDisconnect` does not fire. */
  disconnect(): void;
  /** Every message from the host, already decoded from JSON. */
  onMessage: ChromeEvent<(message: unknown) => void>;
  /** The host went away, or could not be started. */
  onDisconnect: ChromeEvent<() => void>;
}

/** A `chrome.runtime.MessageSender`: who sent a message to the worker. */
export interface MessageSender {
  /** The id of the sender's extension, absent for a web page. */
  id?: string | undefined;
  /** The address of the page or frame that sent it. */
  url?: string | undefined;
}

/** A listener of `chrome.runtime.onMessage`. */
export type MessageListener = (
  message: unknown,
  sender: MessageSender,
  sendResponse: (response?: unknown) => void,
) => boolean | undefined;

/** The resource types of a `declarativeNetRequest` rule the worker writes. */
export type ResourceType = "main_frame" | "sub_frame";

/**
 * A dynamic `declarativeNetRequest` rule as the worker writes it: a redirect
 * whose target is built from the request's own address.
 */
export interface RedirectRule {
  /** Unique among the extension's dynamic rules, from 1. */
  id: number;
  /** Chrome's default; T-4.3's exceptions will need a higher one. */
  priority: number;
  /** Redirects to what `regexSubstitution` makes of the address. */
  action: {
    type: "redirect";
    redirect: { regexSubstitution: string };
  };
  /** Which requests the rule applies to: every field must match. */
  condition: {
    /** Hosts covered, each with its subdomains. */
    requestDomains?: string[];
    /** Matched against the request's whole address. */
    regexFilter: string;
    /** Only pages and frames, never images, scripts or other requests. */
    resourceTypes: ResourceType[];
  };
}

/** A rule as `getDynamicRules` returns it: the worker only reads its id. */
export interface ExistingRule {
  /** The rule's id. */
  id: number;
}

/** The `chrome` APIs the worker uses. */
export interface WorkerApi {
  /** `chrome.runtime`. */
  runtime: {
    /** The extension's own id. */
    readonly id: string;
    /** Why the last callback failed; reading it marks the error as seen. */
    readonly lastError?: { message?: string | undefined } | undefined;
    /** The address of a file of the extension. */
    getURL(path: string): string;
    /** Starts the native messaging host and opens a port to it. */
    connectNative(application: string): NativePort;
    /** Sends a message to the extension's open pages. */
    sendMessage(message: unknown): Promise<unknown>;
    /** Messages from the extension's own pages. */
    onMessage: ChromeEvent<MessageListener>;
    /** The browser started with the extension enabled. */
    onStartup: ChromeEvent<() => void>;
    /** The extension was installed or updated. */
    onInstalled: ChromeEvent<() => void>;
  };
  /** `chrome.declarativeNetRequest`, dynamic rules only. */
  declarativeNetRequest: {
    /** The extension's dynamic rules, which outlive the worker. */
    getDynamicRules(): Promise<ExistingRule[]>;
    /** Removes and adds dynamic rules in one atomic step. */
    updateDynamicRules(options: {
      removeRuleIds?: number[];
      addRules?: RedirectRule[];
    }): Promise<void>;
  };
}
