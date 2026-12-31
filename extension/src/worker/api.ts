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
  /** The tab the sender is open in, absent for the worker itself. */
  tab?: { id?: number | undefined } | undefined;
  /** 0 for that tab's top frame, more for a frame inside it. */
  frameId?: number | undefined;
}

/** A listener of `chrome.runtime.onMessage`. */
export type MessageListener = (
  message: unknown,
  sender: MessageSender,
  sendResponse: (response?: unknown) => void,
) => boolean | undefined;

/** The resource types of a `declarativeNetRequest` rule the worker writes. */
export type ResourceType = "main_frame" | "sub_frame" | "object";

/** What a rule does with the requests it matches. */
export type RuleAction =
  /** Redirects to what `regexSubstitution` makes of the address, or to `url`. */
  | {
      type: "redirect";
      redirect: { regexSubstitution: string } | { url: string };
    }
  /** Lets the request through, whatever lower-priority rules say. */
  | { type: "allow" }
  /** Like `allow`, also for every request of the frame it lets through. */
  | { type: "allowAllRequests" }
  /** Cancels the request. */
  | { type: "block" };

/**
 * A dynamic `declarativeNetRequest` rule as the worker writes it. Of the
 * rules that match a request, Chrome applies the one with the highest
 * priority.
 */
export interface DynamicRule {
  /** Unique among the extension's dynamic rules, from 1. */
  id: number;
  /** From 1, Chrome's default; higher wins. */
  priority: number;
  /** What happens to the requests it matches. */
  action: RuleAction;
  /** Which requests the rule applies to: every field given must match. */
  condition: {
    /** Hosts covered, each with its subdomains. */
    requestDomains?: string[];
    /** Hosts left out, each with its subdomains. */
    excludedRequestDomains?: string[];
    /** Matched against the request's whole address (RE2). */
    regexFilter?: string;
    /** Chrome's own pattern syntax, matched against the whole address. */
    urlFilter?: string;
    /** Whether the filter minds letter case; the worker always says no. */
    isUrlFilterCaseSensitive?: boolean;
    /** The kinds of request covered. */
    resourceTypes?: ResourceType[];
    /** The kinds of request left out. */
    excludedResourceTypes?: ResourceType[];
  };
}

/** A rule as `getDynamicRules` returns it: the worker only reads its id. */
export interface ExistingRule {
  /** The rule's id. */
  id: number;
}

/** What a `chrome.webNavigation` event tells of a navigation. */
export interface NavigationDetails {
  /** The tab that navigates. */
  tabId: number;
  /** 0 for the tab's top frame, more for a frame inside it. */
  frameId: number;
  /** The frame's new address, fragment included. */
  url: string;
}

/** A filter of `chrome.webNavigation` events: addresses with these schemes. */
export interface NavigationFilter {
  /** Any of these; each lists the schemes it takes. */
  url: { schemes: string[] }[];
}

/** A `chrome.webNavigation` event, reduced to adding a filtered listener. */
export interface NavigationEvent {
  /** Registers `listener` for the navigations `filters` lets through. */
  addListener(
    listener: (details: NavigationDetails) => void,
    filters: NavigationFilter,
  ): void;
}

/**
 * A tab, as `chrome.tabs.query` tells of it: only what the worker reads.
 * Without the `tabs` permission, Chrome gives a tab's `url` only where the
 * extension has host access to its page.
 */
export interface Tab {
  /** The tab's id; absent for a tab that is not a browser tab. */
  id?: number | undefined;
  /** Its top frame's address, where the extension may read it. */
  url?: string | undefined;
}

/** What `chrome.permissions.contains` is asked about. */
export interface PermissionQuery {
  /** Host access, as match patterns. */
  origins?: string[];
  /** API permissions. */
  permissions?: string[];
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
  /**
   * `chrome.action`, which needs no permission: the badge on the extension's
   * icon, always that of every tab.
   */
  action: {
    /** Writes the badge's text; an empty one removes the badge. */
    setBadgeText(details: { text: string }): Promise<void>;
    /** The colour behind the text, as `#rrggbb`. */
    setBadgeBackgroundColor(details: { color: string }): Promise<void>;
    /** The colour of the text, as `#rrggbb`. */
    setBadgeTextColor(details: { color: string }): Promise<void>;
  };
  /** `chrome.declarativeNetRequest`, dynamic rules only. */
  declarativeNetRequest: {
    /** The extension's dynamic rules, which outlive the worker. */
    getDynamicRules(): Promise<ExistingRule[]>;
    /** Removes and adds dynamic rules in one atomic step. */
    updateDynamicRules(options: {
      removeRuleIds?: number[];
      addRules?: DynamicRule[];
    }): Promise<void>;
    /**
     * Whether the browser takes a regex in a rule's `regexFilter`; a browser
     * may lack it.
     */
    isRegexSupported?(options: {
      regex: string;
      isCaseSensitive?: boolean;
      requireCapturing?: boolean;
    }): Promise<{ isSupported: boolean; reason?: string }>;
  };
  /**
   * `chrome.webNavigation`: the navigations of tabs, also those no request
   * rule sees (`history.pushState`, a fragment, a page a site's own service
   * worker serves).
   */
  webNavigation: {
    /** A navigation is about to start. */
    onBeforeNavigate: NavigationEvent;
    /** A navigation committed: the tab shows the new document. */
    onCommitted: NavigationEvent;
    /** The page changed its address with the History API. */
    onHistoryStateUpdated: NavigationEvent;
    /** Only the fragment of the address changed. */
    onReferenceFragmentUpdated: NavigationEvent;
  };
  /**
   * `chrome.permissions`, which needs no permission: what the user grants
   * the extension now, and when that changes (T-4.6).
   */
  permissions: {
    /** Whether the extension holds everything `query` names right now. */
    contains(query: PermissionQuery): Promise<boolean>;
    /** The user gave the extension a permission or host access. */
    onAdded: ChromeEvent<() => void>;
    /** The user withheld a permission or host access from the extension. */
    onRemoved: ChromeEvent<() => void>;
  };
  /**
   * `chrome.tabs`, which needs no permission to list tabs or send one
   * elsewhere; host access shows the addresses of http(s) pages.
   */
  tabs: {
    /** Every tab open in every window: `queryInfo` is always `{}`. */
    query(queryInfo: Record<string, never>): Promise<Tab[]>;
    /** Sends the tab `tabId` to `url`. */
    update(tabId: number, properties: { url: string }): Promise<unknown>;
  };
}
