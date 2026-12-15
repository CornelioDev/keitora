# 0022 — Validate the desktop app's forms with VeeValidate functions, not Zod

- **Status:** Accepted
- **Date:** 2026-12-14

## Context

[docs/ui-stack.md](../ui-stack.md) planned forms on VeeValidate + Zod through shadcn-vue's `Form`, and T-3.7's roadmap line names both. T-0.8 left Zod out until the first real form, because no VeeValidate adapter supported a Zod release fixed for advisory GHSA-mrhx-c7xc-m3w5. T-3.7, the Blocklists page, has that first form, so the question came back:

- `@vee-validate/zod` 4.15.1, the latest stable release, supports only Zod 3, and every Zod 3 release has GHSA-mrhx-c7xc-m3w5, fixed in Zod 4.6.6.
- Zod 4's core bundles a `new Function("")` probe and a code generator for faster parsing. T-0.10's acceptance test forbids shipping code that evaluates strings at runtime, and the app's CSP blocks it anyway.
- Keeping Zod 4 meant rewriting its code at build time, through a Vite plugin, to remove the probe and the generator. That is a patch of a dependency's internals that each update could break, and it was rejected.
- The forms of T-3.7 need two small rules: a site pattern, as T-1.4's matcher accepts it, and a blocklist name.

## Decision

- Each form field gets a validation function that returns `true` or a message, translated with `vue-i18n` when the value is checked, so it follows the language. VeeValidate 4's `useForm` takes them in a `validationSchema` object; shadcn-vue's `Form` components are unchanged.
- The rules are pure functions in `apps/desktop/src/lib` (`patternProblem` in `sitePattern.ts`, `nameProblem` in `blocklist.ts`) with unit tests. The site rule is checked against every case of T-1.4's shared fixture (`crates/keitora-core/tests/acceptance/site_matcher.json`).
- The rules mirror the service's checks for quick feedback; the service stays the authority, and its `validation` errors are shown translated.
- Neither `zod` nor `@vee-validate/zod` is a dependency. CONTRIBUTING.md says to remove both when shadcn-vue's CLI adds them with `form`.

## Consequences

- One dependency fewer, with no adapter and no build-time patch, and T-0.10's no-eval test holds without exceptions.
- The rules don't describe the data's shape; the bindings generated from the protocol ([ADR-0021](0021-desktop-ipc-client-server-identity-and-generated-bindings.md)) give the types.
- Later forms follow the same pattern. A form may also pass each function to its field (`FormField :rules`) instead of a `validationSchema`: the Settings page (T-3.9) does, because VeeValidate checks a form-wide schema a few milliseconds late and its field messages must show as soon as Save is pressed.
- Revisit if a schema library with no string evaluation and a maintained VeeValidate adapter appears, or if forms grow nested enough to need schemas.
