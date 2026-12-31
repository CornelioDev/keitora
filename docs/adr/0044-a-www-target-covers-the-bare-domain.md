# 0044 — A `www.` target also covers the bare domain, exactly

- **Status:** Accepted, amends [ADR-0009](0009-textual-rule-matching.md)
- **Date:** 2026-12-31

## Context

In ADR-0009 a target `www.x` didn't cover `x`. With only `www.youtube.com` in the list, typing `youtube.com` went around the block. Ignoring the `www.` altogether was tried on 2026-11-10 and dropped, because `www.google.com` then blocked `mail.google.com`.

## Decision

- **A target whose host is `www.` and a name with at least one dot also covers that name exactly**, with the target's path if it has one. `www.reddit.com` blocks `reddit.com`, not `old.reddit.com`. Only one `www.` is taken off, `www.example` doesn't cover `example`, and `*.www.x` is still the same as `www.x`.
- **Exceptions stay literal**: `www.x` frees `www.x` and its subdomains, never `x`. An exception that frees more than it says would weaken a block.
- **In the extension's rules**, `requestDomains` always covers subdomains too, so the bare domains with the same number of labels share one rule: `requestDomains` with those names, plus a regex that takes only hosts with that many labels. Bare domains with a path get the path rules of [ADR-0027](0027-extension-service-worker-rules-and-block-state.md) with that same start. If the browser refuses the regex, each name gets two `urlFilter` rules instead, one per scheme. Every fallback blocks the exact host at most, never its siblings.

## Alternatives considered

- **Treat `www.x` as `x`**: blocks every sibling subdomain, as it did on 2026-11-10.
- **One regex per bare domain**: 500 targets would take half of Chrome's 1,000 regex rules, and a long name could pass the size limit of one.
- **Store `x` next to `www.x` when the target is added**: `x` covers all its subdomains, and lists already stored would keep the gap.

## Consequences

- Stored lists block the bare domain from the update on, with no change to them.
- Adding `x` from the popup to a list that has only `www.x` answers `already_blocked` and adds nothing, since `x` itself is blocked. To block its other subdomains too, the user adds `x` in the desktop app.
- A `www.` target with a path takes up to twice as many regex rules, so a list with many different paths falls back to looser rules, or whole hosts, sooner.
- Where the `urlFilter` fallback applies, an address with user info (`https://me@x/`) is blocked only by the navigation listener, so not inside a frame.
