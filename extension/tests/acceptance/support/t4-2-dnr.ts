// SPDX-License-Identifier: MIT OR Apache-2.0

// Support for the acceptance tests of T-4.2 (and later of T-4.3): a stand-in
// for `chrome.declarativeNetRequest`'s dynamic rules, and a small evaluator
// that says what the browser would do with a request under those rules.
//
// The tests assert behavior, which URLs are redirected and where, rather than
// the exact shape of the rules, so the worker may build its rules as it likes
// with the condition fields below. The evaluator follows Chrome's documented
// semantics for them:
//
//   - `urlFilter`: `*` is any run of characters, `^` a separator (anything but
//     a letter, a digit, `_ - . %`) or the end of the URL, `|` at either end
//     anchors to the start or the end of the URL, and `||` at the start anchors
//     to the start of the host or of one of its labels. Case-insensitive unless
//     `isUrlFilterCaseSensitive` is true. ASCII only.
//   - `regexFilter`: an RE2 expression, read here as a JavaScript one, with
//     the same case rule. RE2 has no lookaround and no back-references, so a
//     rule with them is refused, as Chrome refuses it.
//   - `requestDomains` / `excludedRequestDomains`: the request's host equals a
//     listed domain or is a subdomain of one. Domains must be lowercase ASCII
//     (punycode), or Chrome refuses the rule.
//   - `resourceTypes` / `excludedResourceTypes`: with neither, a rule matches
//     every type but `main_frame`.
//   - Actions `redirect` (`url`, `extensionPath` or `regexSubstitution`, where
//     `\0` is the whole match and `\1`…`\9` the groups, and only the first
//     match is replaced), `block`, `allow` and `allowAllRequests`. The highest
//     `priority` wins (default 1); at the same priority, allow beats block,
//     which beats redirect.
//
// Added for T-4.3 (path rules and exceptions):
//
//   - The request's URL is what the browser canonicalizes, as WHATWG's URL
//     parser does (`new URL`): lowercase scheme and host, punycode, IPv4 in
//     dotted decimal, IPv6 compressed, `.` and `..` segments (also `%2e`)
//     resolved, no fragment. User info stays in it, and a trailing dot of the
//     host stays too: `requestDomains` does not cover `reddit.com.` or
//     `reddit.com..`. On top of WHATWG, the path's percent-encoded letters,
//     digits, `-`, `_` and `~` are decoded (`%73horts` is `shorts`, `%5F` is
//     `_`), as Chromium's path canonicalizer does (url_canon_path.cc marks
//     them UNESCAPE), so a rule needs no encoded spelling of each character.
//     An encoded `.` (outside a dot segment), `/`, `\`, `;` or any other
//     character stays encoded, as in Chromium. (Changed for T-4.3 on
//     2026-12-21, with the regex size below: the fake used to leave the path
//     encoded, which demanded encoded spellings no regex of the real size
//     fits.)
//   - A redirect to another http(s) address is a new request, which the rules
//     see again, as Chrome's request life cycle goes back to `onBeforeRequest`
//     after a redirect. More than 20 redirects of one request fail the test.
//   - `allowAllRequests` matched by a frame's own navigation also allows every
//     request inside that frame, at that rule's priority, as in Chrome. A
//     request can be evaluated inside a list of frames (top frame first).
//   - Each regex is capped like Chrome caps it (2 KB of compiled RE2
//     memory). The fake cannot compile RE2, so its stand-in refuses as
//     `memoryLimitExceeded` any regex longer than MAX_REGEX_LENGTH (120)
//     characters, in `isRegexSupported` and in `updateDynamicRules` alike;
//     see MAX_REGEX_LENGTH for the measurements behind that number. A shorter
//     regex may still be too big for Chrome, which only the browser can tell,
//     so a worker should ask `isRegexSupported` rather than count characters.
//   - `failUpdates` makes the next updates fail as Chrome sometimes fails one
//     (an internal error), changing nothing, and `attempts` counts them all.
//
// Any other condition field or action makes the evaluator throw, so that a
// rule it cannot judge fails a test loudly instead of passing it by accident.
// Updates are atomic and checked like Chrome checks them: an invalid rule, a
// duplicate id or a limit exceeded rejects the whole update and changes
// nothing.

/** The resource types of `chrome.declarativeNetRequest.ResourceType`. */
export type ResourceType =
  | "main_frame"
  | "sub_frame"
  | "stylesheet"
  | "script"
  | "image"
  | "font"
  | "object"
  | "xmlhttprequest"
  | "ping"
  | "csp_report"
  | "media"
  | "websocket"
  | "webtransport"
  | "webbundle"
  | "other";

/** A rule, typed loosely: the worker's own types may be narrower. */
export interface DnrRule {
  id: number;
  priority?: number;
  action: {
    type: string;
    redirect?: {
      url?: string;
      extensionPath?: string;
      regexSubstitution?: string;
      transform?: unknown;
    };
  };
  condition: Record<string, unknown>;
}

/** The argument of `updateDynamicRules`. */
export interface DnrUpdate {
  removeRuleIds?: number[];
  addRules?: DnrRule[];
}

/** What the browser does with one request. */
export type Verdict =
  | { kind: "none" }
  | { kind: "redirect"; to: string }
  | { kind: "block" }
  | { kind: "allow" };

/** Chrome's limit on dynamic rules that are not "safe" (redirects are not). */
export const MAX_UNSAFE_DYNAMIC_RULES = 5_000;

/** Chrome's limit on regex rules, dynamic and session together. */
export const MAX_REGEX_RULES = 1_000;

// The fake's stand-in for Chrome's 2 KB memory cap on one regex: a longer
// `regexFilter` is refused as `memoryLimitExceeded`.
//
// The cap is on RE2's compiled program, not on characters, and capturing
// groups, alternations and character classes cost far more than their
// length suggests. Measured on 2026-12-21 in Edge 159 (headless, the built
// extension loaded unpacked) with `declarativeNetRequest.isRegexSupported`
// and `testMatchOutcome`, case-insensitive (case-sensitive gave the same
// answers):
//
//   accepted:
//     `^(https?://)(?:[^/?#]*@)?([^/?#]*)/shorts(?:[/?#;]|$).*$` (56 chars),
//     the same with `|%2f|%5c|%3b` separators (68), with `shorts` spelled
//     `(?:s|%73)(?:h|%68)…` (116), with `(?:/(?:\.|%2e){0,2})*` before
//     `/shorts` (77); `^https?://[^/?#]*/shorts(?:[/?#;]|$)` (36);
//     `^https?://(?:[^/?#]*@)?[^/?#]*/feed/trending(?:/[^?#]*)?(?:[?#].*)?$`
//     (68); T-4.2's trailing-dot rule (72).
//   refused (`memoryLimitExceeded`):
//     the dots prefix with encoded separators and the encoded spelling of
//     `shorts` (161); a literal path of 200 characters after the capturing
//     prefix (249) and of 400 (447); and every path regex of T-4.3's first
//     implementation: `a.com/x` (404), `youtube.com/shorts` (524),
//     `reddit.com/r/all` (550), an exception's literal fallback (264).
//
// 120 characters sits below every refused regex and above every accepted
// one, so a worker whose rules pass here is unlikely to see Chrome refuse
// them; the browser stays the judge (`isRegexSupported`).
export const MAX_REGEX_LENGTH = 120;

/** How many redirects of one request the browser follows. */
export const MAX_REDIRECTS = 20;

/** What Chrome says when an update fails for a reason of its own. */
export const INTERNAL_ERROR = "Internal error.";

const ACTIONS = ["allow", "allowAllRequests", "block", "redirect"] as const;

const CONDITION_KEYS = new Set([
  "urlFilter",
  "regexFilter",
  "isUrlFilterCaseSensitive",
  "requestDomains",
  "excludedRequestDomains",
  "resourceTypes",
  "excludedResourceTypes",
]);

const RESOURCE_TYPES = new Set<string>([
  "main_frame",
  "sub_frame",
  "stylesheet",
  "script",
  "image",
  "font",
  "object",
  "xmlhttprequest",
  "ping",
  "csp_report",
  "media",
  "websocket",
  "webtransport",
  "webbundle",
  "other",
]);

function isAscii(text: string): boolean {
  return [...text].every((char) => char.charCodeAt(0) < 0x80);
}

function stringList(value: unknown, field: string): string[] | undefined {
  if (value === undefined) {
    return undefined;
  }
  if (
    !Array.isArray(value) ||
    value.length === 0 ||
    !value.every((item) => typeof item === "string")
  ) {
    throw new Error(`${field} must be a non-empty list of strings`);
  }
  return value as string[];
}

function regexOf(source: string, caseSensitive: boolean): RegExp {
  return new RegExp(source, caseSensitive ? "" : "i");
}

/** Why Chrome would refuse a regex, or `undefined` if it takes it. */
function regexProblem(
  source: string,
): "syntaxError" | "memoryLimitExceeded" | undefined {
  if (/\(\?<?[=!]|\\[1-9]/.test(source)) {
    // RE2 has no lookaround or back-reference.
    return "syntaxError";
  }
  try {
    regexOf(source, true);
  } catch {
    return "syntaxError";
  }
  return source.length > MAX_REGEX_LENGTH ? "memoryLimitExceeded" : undefined;
}

/** Checks one rule as Chrome does before accepting it. */
export function checkRule(rule: DnrRule): void {
  if (!Number.isInteger(rule.id) || rule.id < 1) {
    throw new Error(`rule id ${String(rule.id)} must be an integer >= 1`);
  }
  if (
    rule.priority !== undefined &&
    (!Number.isInteger(rule.priority) || rule.priority < 1)
  ) {
    throw new Error(`rule ${rule.id}: priority must be an integer >= 1`);
  }
  const action = rule.action as { type?: unknown } | undefined;
  if (
    typeof action?.type !== "string" ||
    !(ACTIONS as readonly string[]).includes(action.type)
  ) {
    throw new Error(
      `rule ${rule.id}: action ${String(action?.type)} is not one the tests evaluate`,
    );
  }
  const condition = rule.condition as Record<string, unknown> | undefined;
  if (typeof condition !== "object" || condition === null) {
    throw new Error(`rule ${rule.id}: condition is missing`);
  }
  for (const key of Object.keys(condition)) {
    if (!CONDITION_KEYS.has(key)) {
      throw new Error(
        `rule ${rule.id}: condition.${key} is not one the tests evaluate`,
      );
    }
  }
  const { urlFilter, regexFilter } = condition;
  if (urlFilter !== undefined && regexFilter !== undefined) {
    throw new Error(`rule ${rule.id}: urlFilter and regexFilter together`);
  }
  if (urlFilter !== undefined) {
    if (typeof urlFilter !== "string" || urlFilter === "") {
      throw new Error(`rule ${rule.id}: urlFilter must be a non-empty string`);
    }
    if (!isAscii(urlFilter)) {
      throw new Error(`rule ${rule.id}: urlFilter must be ASCII`);
    }
    if (urlFilter.startsWith("||*")) {
      throw new Error(`rule ${rule.id}: urlFilter cannot start with ||*`);
    }
  }
  if (regexFilter !== undefined) {
    if (typeof regexFilter !== "string" || regexFilter === "") {
      throw new Error(
        `rule ${rule.id}: regexFilter must be a non-empty string`,
      );
    }
    if (!isAscii(regexFilter)) {
      throw new Error(`rule ${rule.id}: regexFilter must be ASCII`);
    }
    const problem = regexProblem(regexFilter);
    if (problem === "syntaxError") {
      throw new Error(
        `rule ${rule.id}: not a regex RE2 accepts (no lookaround or back-reference)`,
      );
    }
    if (problem === "memoryLimitExceeded") {
      throw new Error(
        `rule ${rule.id}: regexFilter of ${regexFilter.length} characters exceeds the memory limit`,
      );
    }
  }
  for (const field of ["requestDomains", "excludedRequestDomains"]) {
    for (const domain of stringList(condition[field], field) ?? []) {
      if (
        domain === "" ||
        !isAscii(domain) ||
        domain !== domain.toLowerCase()
      ) {
        throw new Error(
          `rule ${rule.id}: ${field} entry "${domain}" must be lowercase punycode`,
        );
      }
    }
  }
  const types = stringList(condition.resourceTypes, "resourceTypes") ?? [];
  const excluded =
    stringList(condition.excludedResourceTypes, "excludedResourceTypes") ?? [];
  for (const type of [...types, ...excluded]) {
    if (!RESOURCE_TYPES.has(type)) {
      throw new Error(`rule ${rule.id}: unknown resource type ${type}`);
    }
  }
  if (types.some((type) => excluded.includes(type))) {
    throw new Error(`rule ${rule.id}: a type both included and excluded`);
  }
  if (action.type === "redirect") {
    const redirect = rule.action.redirect;
    const given = [
      "url",
      "extensionPath",
      "regexSubstitution",
      "transform",
    ].filter(
      (key) =>
        redirect !== undefined && Reflect.get(redirect, key) !== undefined,
    );
    if (given.length !== 1) {
      throw new Error(`rule ${rule.id}: a redirect needs exactly one target`);
    }
    if (redirect?.transform !== undefined) {
      throw new Error(`rule ${rule.id}: redirect.transform is not evaluated`);
    }
    if (
      redirect?.extensionPath !== undefined &&
      !redirect.extensionPath.startsWith("/")
    ) {
      throw new Error(`rule ${rule.id}: extensionPath must start with /`);
    }
    if (redirect?.url !== undefined) {
      new URL(redirect.url);
    }
    if (
      redirect?.regexSubstitution !== undefined &&
      regexFilter === undefined
    ) {
      throw new Error(`rule ${rule.id}: regexSubstitution needs a regexFilter`);
    }
  }
}

function urlFilterMatches(
  filter: string,
  href: string,
  hostStart: number,
  hostEnd: number,
  caseSensitive: boolean,
): boolean {
  let rest = filter;
  let anchor: "none" | "url" | "domain" = "none";
  if (rest.startsWith("||")) {
    anchor = "domain";
    rest = rest.slice(2);
  } else if (rest.startsWith("|")) {
    anchor = "url";
    rest = rest.slice(1);
  }
  let end = "";
  if (rest.endsWith("|")) {
    end = "$";
    rest = rest.slice(0, -1);
  }
  const body = [...rest]
    .map((char) => {
      if (char === "*") {
        return ".*";
      }
      if (char === "^") {
        return "(?:[^A-Za-z0-9_.%-]|$)";
      }
      return char.replace(/[.*+?^${}()|[\]\\/-]/g, "\\$&");
    })
    .join("");
  if (anchor === "none") {
    return regexOf(`${body}${end}`, caseSensitive).test(href);
  }
  const anchored = regexOf(`^${body}${end}`, caseSensitive);
  if (anchor === "url") {
    return anchored.test(href);
  }
  for (let start = hostStart; start < hostEnd; start += 1) {
    if (start === hostStart || href[start - 1] === ".") {
      if (anchored.test(href.slice(start))) {
        return true;
      }
    }
  }
  return false;
}

function coversHost(domains: string[], host: string): boolean {
  return domains.some(
    (domain) => host === domain || host.endsWith(`.${domain}`),
  );
}

function conditionMatches(
  condition: Record<string, unknown>,
  url: URL,
  type: ResourceType,
): boolean {
  const href = url.href;
  const host = url.hostname;
  const caseSensitive = condition.isUrlFilterCaseSensitive === true;

  const types = condition.resourceTypes as string[] | undefined;
  const excludedTypes = condition.excludedResourceTypes as string[] | undefined;
  if (types !== undefined) {
    if (!types.includes(type)) {
      return false;
    }
  } else if (excludedTypes !== undefined) {
    if (excludedTypes.includes(type)) {
      return false;
    }
  } else if (type === "main_frame") {
    return false;
  }

  const domains = condition.requestDomains as string[] | undefined;
  if (domains !== undefined && !coversHost(domains, host)) {
    return false;
  }
  const excludedDomains = condition.excludedRequestDomains as
    string[] | undefined;
  if (excludedDomains !== undefined && coversHost(excludedDomains, host)) {
    return false;
  }

  if (typeof condition.urlFilter === "string") {
    // The host starts after `scheme://` and any user info, whose own `@` the
    // URL parser has percent-encoded.
    const authorityStart = url.protocol.length + 2;
    const hostStart =
      url.username === "" && url.password === ""
        ? authorityStart
        : href.indexOf("@", authorityStart) + 1;
    const hostEnd = hostStart + url.host.length;
    if (
      !urlFilterMatches(
        condition.urlFilter,
        href,
        hostStart,
        hostEnd,
        caseSensitive,
      )
    ) {
      return false;
    }
  }
  if (typeof condition.regexFilter === "string") {
    if (!regexOf(condition.regexFilter, caseSensitive).test(href)) {
      return false;
    }
  }
  return true;
}

function redirectTarget(rule: DnrRule, url: URL, extensionId: string): string {
  const redirect = rule.action.redirect ?? {};
  if (redirect.url !== undefined) {
    return redirect.url;
  }
  if (redirect.extensionPath !== undefined) {
    return `chrome-extension://${extensionId}${redirect.extensionPath}`;
  }
  if (redirect.regexSubstitution !== undefined) {
    const regexFilter = rule.condition.regexFilter as string;
    const caseSensitive = rule.condition.isUrlFilterCaseSensitive === true;
    const replacement = redirect.regexSubstitution
      .replace(/\$/g, "$$$$")
      .replace(/\\([0-9])/g, (_match, digit: string) =>
        digit === "0" ? "$&" : `$${digit}`,
      );
    return url.href.replace(regexOf(regexFilter, caseSensitive), replacement);
  }
  throw new Error(`rule ${rule.id}: a redirect the evaluator cannot follow`);
}

const ACTION_RANK: Record<string, number> = {
  allow: 0,
  allowAllRequests: 1,
  block: 2,
  redirect: 3,
};

/** A rule that matches a request, with the priority it competes at. */
interface Candidate {
  priority: number;
  rule: DnrRule;
}

/**
 * The request's URL as the browser hands it to the rules: WHATWG's parse,
 * without the fragment, and with the path's percent-encoded letters, digits,
 * `-`, `_` and `~` decoded, as Chromium decodes them.
 */
function canonical(url: string): URL {
  const request = new URL(url);
  request.hash = "";
  const path = request.pathname.replace(
    /%([0-9A-Fa-f]{2})/g,
    (escaped, hex: string) => {
      const char = String.fromCharCode(Number.parseInt(hex, 16));
      return /^[A-Za-z0-9_~-]$/.test(char) ? char : escaped;
    },
  );
  if (path !== request.pathname) {
    request.pathname = path;
  }
  return request;
}

/** The rules that match a request, each checked as Chrome checks it. */
function candidates(
  rules: readonly DnrRule[],
  request: URL,
  type: ResourceType,
): Candidate[] {
  return rules
    .filter((rule) => {
      checkRule(rule);
      return conditionMatches(rule.condition, request, type);
    })
    .map((rule) => ({ priority: rule.priority ?? 1, rule }));
}

/** The candidate Chrome applies: highest priority, then allow first. */
function strongest(all: readonly Candidate[]): Candidate | undefined {
  return [...all].sort((a, b) => {
    const byPriority = b.priority - a.priority;
    if (byPriority !== 0) {
      return byPriority;
    }
    return (
      (ACTION_RANK[a.rule.action.type] ?? 9) -
      (ACTION_RANK[b.rule.action.type] ?? 9)
    );
  })[0];
}

/**
 * The `allowAllRequests` rules that the frames around a request pass on to
 * it: each frame's own navigation (`main_frame` for the top one) is matched
 * against the rules, and one that `allowAllRequests` wins allows everything
 * inside that frame at its priority.
 */
function inherited(
  rules: readonly DnrRule[],
  frames: readonly string[],
): Candidate[] {
  const carried: Candidate[] = [];
  frames.forEach((frame, depth) => {
    const type: ResourceType = depth === 0 ? "main_frame" : "sub_frame";
    const winner = strongest([
      ...candidates(rules, canonical(frame), type),
      ...carried,
    ]);
    if (winner?.rule.action.type === "allowAllRequests") {
      carried.push(winner);
    }
  });
  return carried;
}

/** What the browser does with one request, before following redirects. */
function evaluateOnce(
  rules: readonly DnrRule[],
  url: string,
  type: ResourceType,
  extensionId: string,
  carried: readonly Candidate[],
): Verdict {
  const request = canonical(url);
  const winner = strongest([...candidates(rules, request, type), ...carried]);
  if (winner === undefined) {
    return { kind: "none" };
  }
  switch (winner.rule.action.type) {
    case "allow":
    case "allowAllRequests":
      return { kind: "allow" };
    case "block":
      return { kind: "block" };
    default:
      return {
        kind: "redirect",
        to: redirectTarget(winner.rule, request, extensionId),
      };
  }
}

/**
 * What the browser does with a request for `url` of type `type` under
 * `rules`, made inside `frames` (the addresses of the frames around it, top
 * frame first; none for a top-level navigation). The URL is canonicalized
 * first, as the browser canonicalizes a request's URL. A redirect to another
 * http(s) address is followed, as the browser follows it, so the verdict is
 * where the request ends: `none` or `allow` mean the person reaches the last
 * address, a redirect elsewhere (the block page) is where they land.
 */
export function evaluate(
  rules: readonly DnrRule[],
  url: string,
  type: ResourceType,
  extensionId: string,
  frames: readonly string[] = [],
): Verdict {
  const carried = inherited(rules, frames);
  let current = url;
  for (let hop = 0; hop <= MAX_REDIRECTS; hop += 1) {
    const verdict = evaluateOnce(rules, current, type, extensionId, carried);
    if (verdict.kind !== "redirect") {
      return verdict;
    }
    const next = new URL(verdict.to);
    if (next.protocol !== "http:" && next.protocol !== "https:") {
      return verdict;
    }
    current = verdict.to;
  }
  throw new Error(`more than ${MAX_REDIRECTS} redirects for ${url}`);
}

/**
 * `chrome.declarativeNetRequest` with dynamic rules only, in its promise form
 * (a callback, if given, is called too, with `runtime.lastError` set on
 * failure). Rules persist in the fake as they persist in the browser, so a
 * test can start the worker with rules "from a previous run" in place.
 */
export class DnrFake {
  /** The rule sets committed by each successful update, in order. */
  readonly history: DnrRule[][] = [];
  /** Why each refused update was refused (not counting `failUpdates`). */
  readonly refused: string[] = [];
  /** How many of the next updates fail with {@link INTERNAL_ERROR}. */
  failUpdates = 0;
  /** How many times `updateDynamicRules` was called, failed or not. */
  attempts = 0;

  readonly api: {
    MAX_NUMBER_OF_REGEX_RULES: number;
    MAX_NUMBER_OF_DYNAMIC_RULES: number;
    isRegexSupported(
      options: {
        regex: string;
        isCaseSensitive?: boolean;
        requireCapturing?: boolean;
      },
      callback?: (result: { isSupported: boolean; reason?: string }) => void,
    ): Promise<{ isSupported: boolean; reason?: string }>;
    getDynamicRules(
      filter?: unknown,
      callback?: (rules: DnrRule[]) => void,
    ): Promise<DnrRule[]>;
    updateDynamicRules(
      options: DnrUpdate,
      callback?: () => void,
    ): Promise<void>;
  };

  private rules: DnrRule[] = [];

  constructor(
    private readonly extensionId: string,
    private readonly setLastError: (message: string | undefined) => void,
  ) {
    this.api = {
      MAX_NUMBER_OF_REGEX_RULES: MAX_REGEX_RULES,
      MAX_NUMBER_OF_DYNAMIC_RULES: MAX_UNSAFE_DYNAMIC_RULES,
      isRegexSupported: (options, callback) => {
        const reason = regexProblem(options.regex);
        const result =
          reason === undefined
            ? { isSupported: true }
            : { isSupported: false, reason };
        if (callback !== undefined) {
          void Promise.resolve().then(() => {
            callback({ ...result });
          });
        }
        return Promise.resolve({ ...result });
      },
      getDynamicRules: (filter, callback) => {
        const cb = typeof filter === "function" ? filter : callback;
        const ids =
          typeof filter === "object" && filter !== null
            ? (filter as { ruleIds?: number[] }).ruleIds
            : undefined;
        const copy = structuredClone(
          ids === undefined
            ? this.rules
            : this.rules.filter((rule) => ids.includes(rule.id)),
        );
        if (typeof cb === "function") {
          void Promise.resolve().then(() => {
            (cb as (rules: DnrRule[]) => void)(structuredClone(copy));
          });
        }
        return Promise.resolve(copy);
      },
      updateDynamicRules: (options, callback) => this.update(options, callback),
    };
  }

  /** Puts rules in place as a previous run of the extension left them. */
  preload(rules: DnrRule[]): void {
    for (const rule of rules) {
      checkRule(rule);
    }
    this.rules = structuredClone(rules);
  }

  /** The dynamic rules in place now. */
  get current(): DnrRule[] {
    return structuredClone(this.rules);
  }

  /**
   * What the browser does now with a request for `url`, made inside
   * `frames` (top frame first) if given.
   */
  verdict(
    url: string,
    type: ResourceType = "main_frame",
    frames: readonly string[] = [],
  ): Verdict {
    return evaluate(this.rules, url, type, this.extensionId, frames);
  }

  /** What the browser did with a request under an earlier rule set. */
  verdictUnder(
    rules: readonly DnrRule[],
    url: string,
    type: ResourceType = "main_frame",
  ): Verdict {
    return evaluate(rules, url, type, this.extensionId);
  }

  private update(options: DnrUpdate, callback?: () => void): Promise<void> {
    let failure: string | undefined;
    this.attempts += 1;
    if (this.failUpdates > 0) {
      this.failUpdates -= 1;
      failure = INTERNAL_ERROR;
    } else {
      try {
        this.apply(options);
      } catch (error) {
        failure = error instanceof Error ? error.message : String(error);
        this.refused.push(failure);
      }
    }
    if (callback !== undefined) {
      void Promise.resolve().then(() => {
        this.setLastError(failure);
        callback();
        this.setLastError(undefined);
      });
    }
    return failure === undefined
      ? Promise.resolve()
      : Promise.reject(new Error(failure));
  }

  private apply(options: DnrUpdate): void {
    const remove = new Set(options.removeRuleIds ?? []);
    const add = structuredClone(options.addRules ?? []);
    const next = this.rules.filter((rule) => !remove.has(rule.id));
    const ids = new Set(next.map((rule) => rule.id));
    for (const rule of add) {
      checkRule(rule);
      if (ids.has(rule.id)) {
        throw new Error(`Rule with id ${rule.id} does not have a unique ID.`);
      }
      ids.add(rule.id);
      next.push(rule);
    }
    if (next.length > MAX_UNSAFE_DYNAMIC_RULES) {
      throw new Error("Dynamic rule count exceeded.");
    }
    if (
      next.filter((rule) => rule.condition.regexFilter !== undefined).length >
      MAX_REGEX_RULES
    ) {
      throw new Error("Regex rule count exceeded.");
    }
    this.rules = next;
    this.history.push(structuredClone(next));
  }
}
