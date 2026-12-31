# AGENTS.md

Guidance for AI coding agents (Claude Code, Codex, Cursor, etc.) working in this repository. Human contributors should read [CONTRIBUTING.md](CONTRIBUTING.md); everything here applies to them too.

## Project in one paragraph

Keitora is an open-source Pomodoro timer for Windows that blocks distracting **websites** and **applications** during focus sessions, with a **strict mode** that prevents the session from being stopped early. A privileged Windows service (Rust) is the single source of truth; a desktop UI (Tauri 2 + Vue 3) and a browser extension (Manifest V3) are untrusted clients that talk to it over IPC. See [docs/architecture.md](docs/architecture.md).

## Workflow

Work happens one roadmap task at a time, in the loop defined in **[docs/workflow.md](docs/workflow.md)**: the QA engineer writes acceptance tests first, the developer implements without touching them, CI and an independent security reviewer verify, and the maintainer approves from a plain-language report. Read that document before starting any task.

In short:

1. Find the active phase and next task in [docs/roadmap.md](docs/roadmap.md) → **Current status** (respect `Depends on:`).
2. Never modify acceptance tests (`**/tests/acceptance*`) unless you are the QA engineer.
3. Nothing is done until `just check` passes, QA and security both return PASS, and the maintainer approves.
4. On approval: tick the task, update **Current status**, add an ADR in `docs/adr/` for architectural decisions, then open a GitHub pull request titled with a Conventional Commit referencing the task (`feat(core): add pomodoro state machine (T-1.3)`) and squash-merge it once the required checks pass. The squash keeps the sign-off (`-s`) of the branch's commits. Never push to `main` directly; its ruleset's `pull_request` rule requires a pull request ([CONTRIBUTING.md](CONTRIBUTING.md#pull-requests)). Don't edit `CHANGELOG.md` or a version number, and don't merge the release pull request or approve the `release` environment: `release-please` writes them, going by the type in the pull request's title, and only the maintainer releases ([CONTRIBUTING.md](CONTRIBUTING.md#releases)).
5. If blocked, mark the task `[~]`, write the reason in **Current status**, and stop.

Task states: `[ ]` todo · `[~]` in progress / blocked · `[x]` done.

## Repository layout

```
keitora/
├── crates/
│   ├── keitora-core/      # Pure domain logic: model, pomodoro engine, rule matching. No OS deps.
│   ├── keitora-ipc/       # IPC protocol: message types, versioning, framing. No OS deps.
│   ├── keitora-sys/       # Safe wrappers around Win32 calls: the only crate with `unsafe`.
│   ├── keitora-service/   # Windows service: process blocking, persistence, IPC server.
│   └── keitora-nmh/       # Native messaging host: browser extension ⇄ service bridge.
├── apps/desktop/          # Tauri 2 app. `src/` = Vue 3 frontend, `src-tauri/` = Rust IPC client.
├── extension/             # Manifest V3 extension for Chrome and Edge (TypeScript).
├── installer/             # WiX v6 MSI sources (`just msi`, ADR-0035).
├── fuzz/                  # cargo-fuzz targets: a workspace of its own, on a pinned nightly (ADR-0034).
├── docs/                  # Architecture, roadmap, ADRs, threat model, UI stack.
└── .github/               # CI workflows, issue and PR templates.
```

## Hard rules

- **`keitora-core` and `keitora-ipc` are pure.** No `windows` crate, no `std::process`, no network, no direct system clock. Time comes in through the injectable `Clock` trait. Both crates use `#![forbid(unsafe_code)]`, and their own `clippy.toml` bans reading the clock and `std::process`; it replaces the root one, so it repeats the root's settings.
- **The UI and the extension are untrusted.** The service validates every incoming message. No client request can shorten, pause, or cancel an active strict session, or edit the blocklist it uses.
- **`unsafe` lives only in `crates/keitora-sys`**, one safe wrapper per Win32 call, each `unsafe` block with a `// SAFETY:` comment ([ADR-0012](docs/adr/0012-isolate-unsafe-code-in-keitora-sys.md)). Every other crate has `#![forbid(unsafe_code)]`.
- **The service never uses `FakeClock`.** Its one clock is `keitora_service::clock::SystemClock`, created by the service, never chosen by a client. `keitora_core::clock::FakeClock` is for tests: the `clippy.toml` of `keitora-service`, `keitora-nmh`, `keitora-sys` and `keitora-desktop` bans it, and repeats the root settings like the pure crates' own.
- **No telemetry.** Nothing leaves the user's machine unless an opt-in feature is explicitly enabled: today, only the desktop app's check for new versions ([ADR-0045](docs/adr/0045-opt-in-check-for-new-versions-from-the-webview.md)), and in the future, maybe sync.
- **Don't build UI from scratch.** Check [shadcn-vue](https://www.shadcn-vue.com) first; custom components only for domain-specific pieces listed in [docs/ui-stack.md](docs/ui-stack.md). Generated `components/ui/*` files are only edited for tokens or variants.
- **No hard-coded UI strings.** All user-facing text goes through `vue-i18n` (`en` and `es` from day one).
- **Every new source file** starts with an SPDX header: `// SPDX-License-Identifier: MIT OR Apache-2.0` (or `<!-- … -->` in `.vue`/`.html`, `/* … */` in `.css`, `#` in PowerShell). Source files are code: Rust, TypeScript, JavaScript, Vue, HTML, CSS and scripts. Configuration files (TOML, JSON, YAML, dotfiles such as `.gitignore`), documentation, and files generated by tools, such as lockfiles, don't carry one.

## Conventions

| Area | Convention |
|---|---|
| Language | English for code, comments, commits, docs. UI is localized. |
| Commits | [Conventional Commits](https://www.conventionalcommits.org) + DCO sign-off |
| Versioning | [SemVer](https://semver.org), one version for the whole project; `release-please` sets it and generates the changelog |
| Rust | [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/); `rustfmt`; `clippy` with workspace lints; `thiserror` in libraries, `anyhow` only in binaries; no `unwrap()`/`expect()` or other panicking operations outside tests (enforced by the workspace lints in `Cargo.toml` and `clippy.toml`); public items documented (`missing_docs` warns) |
| Vue | [Vue style guide](https://vuejs.org/style-guide/) priority A–B; Composition API with `<script setup lang="ts">`; `PascalCase` single-file components; composables named `useXxx` in `src/composables/` |
| TypeScript | `strict: true`, no `any` without a justifying comment |
| Formatting | `rustfmt`, Prettier (TS/Vue/JSON/MD), `.editorconfig` |
| Tests | Rust: `cargo test` (unit next to code, in a separate file in `keitora-core` and `keitora-ipc`; integration in `tests/`; see *Writing Rust tests* below). Frontend: Vitest + Vue Test Utils |
| Accessibility | WCAG 2.2 AA: keyboard reachable, visible focus, labels on all controls |

### Writing Rust tests

The workspace lints that keep panics out of the service also apply to test code, with a few exemptions. To keep `clippy -D warnings` passing:

- Integration-test files (including `crates/<crate>/tests/acceptance_t<phase>_<n>.rs`) start with the SPDX header, then a `//!` doc comment (acceptance tests list which criterion each test covers), then `#![cfg(test)]`. The `//!` satisfies `missing_docs`; `#![cfg(test)]` lets helper functions in the file use `unwrap`, `expect`, `panic!` and indexing, as `#[test]` functions and `#[cfg(test)]` modules already can.
- Unit tests go in a `#[cfg(test)] mod tests` in the source file, except in `keitora-core` and `keitora-ipc`, where they live in a sibling file declared with `#[cfg(test)] mod tests;` (`src/engine.rs` with `src/engine/tests.rs`, `src/lib.rs` with `src/tests.rs`). `just coverage` doesn't measure files named `tests.rs`, so the 90 % covers production code only instead of counting test lines. These files start with the SPDX header and need no `//!` or `#![cfg(test)]`: they are `#[cfg(test)]` modules, so the same lint exemptions apply. The one exception is the inline placeholder test in `keitora-ipc`'s `lib.rs`, until that crate has real code (`keitora-core` deleted its own in T-1.1). `just check` enforces this in those two crates ([CONTRIBUTING.md](CONTRIBUTING.md#development-setup) says what it can't see, which is still for review): the library, in the dev profile with all features, can't compile a file with such a name; a file only tests read must have such a name; `#[test]` goes only in such a file; `#[cfg(test)]` in a measured file goes only directly before `mod tests;`, with no other attribute; and `#[cfg(not(test))]`, `cfg_attr(test` and any `cfg` on `debug_assertions` go nowhere in the crate.
- End-to-end tests of the service, which drive `keitora-service --console` over the real pipe, include T-2.9's harness instead of writing their own; [CONTRIBUTING.md](CONTRIBUTING.md#end-to-end-tests-of-the-service) says how, and that they need `\\.\pipe\keitora` free.
- Acceptance test files of one crate share a harness instead of copying it: it lives in a module under `tests/acceptance_<topic>/`, which keeps it protected like the tests, and each file includes it with `#[path = "acceptance_<topic>/<file>.rs"] mod <name>;` right after `#![cfg(test)]`, as `keitora-service` does with `acceptance_t2_9/harness.rs`.
- Don't mark items `pub` in test files; `pub` items at a test crate's root trigger `missing_docs` and `missing_debug_implementations`.
- These lints apply to all test code too; use the alternative:
  - `unreachable!` → `panic!("…")`; never commit `todo!` or `unimplemented!`.
  - `&s[a..b]` → `s.get(a..b).expect("…")`.
  - Narrowing `x as u32` → `u32::try_from(x).expect("…")`.
  - `split_at` / `split_at_mut` → `split_at_checked(n).expect("…")`.
  - `Iterator::sum` / `product` → `try_fold(0, |acc, &x| acc.checked_add(x)).expect("…")`, or a `for` loop with `+=` inside a `#[test]` function. A plain `fold(0, |acc, x| acc + x)` trips `clippy::unnecessary_fold`, which suggests the banned `sum`.
- Arithmetic (`+`, `-`, `*`, `+=`, also on `Duration`) is fine inside `#[test]` functions and closures within them. Helper functions, even in `#[cfg(test)]` code, use `checked_*` plus `expect("…")`. Literal-only arithmetic such as `25 * 60` is always fine.
- If a test genuinely needs a linted construct, opt out at the narrowest scope with `#[expect(<lint>, reason = "…")]` on the statement or test function, never `#[allow]`. The reason is mandatory, and clippy reports the `expect` once it is no longer needed.

## Commands

`just check` runs the checks below, in order, stopping at the first failure, and is the main gate used by agents and CI. CI runs more than it does ([CONTRIBUTING.md](CONTRIBUTING.md#what-ci-runs)): `just coverage`, the npm advisory check, the acceptance test check, the MSI's build and tests, and CodeQL. It runs `pnpm install --frozen-lockfile` in each frontend package first, so it also works on a fresh clone whose path is short enough ([CONTRIBUTING.md](CONTRIBUTING.md#development-setup) gives the limit), and it runs the `cargo` checks with `--locked`.

```bash
# Rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
node scripts/check-unit-test-layout.mjs  # unit test convention of keitora-core and keitora-ipc
cargo test --workspace                 # doctests included, such as the crate-level examples
cargo doc --workspace --no-deps        # with RUSTDOCFLAGS="-D warnings"
cargo deny check                       # licenses, advisories, duplicate deps

# Desktop app (from apps/desktop)
pnpm lint && pnpm typecheck && pnpm test
pnpm tauri dev

# Extension (from extension)
pnpm lint && pnpm typecheck && pnpm test && pnpm build

# Tests of the Node.js scripts
node --test scripts/check-acceptance-tests.spec.mjs scripts/check-npm-audit.spec.mjs scripts/check-npm-licenses.spec.mjs scripts/check-unit-test-layout.spec.mjs scripts/build-msi.spec.mjs scripts/build-sounds.spec.mjs scripts/clippy-config.spec.mjs scripts/run-on-staged.spec.mjs

# Run the service without installing it (development); its files go to %LOCALAPPDATA%\Keitora-dev
cargo run -p keitora-service -- --console
```

`just fuzz <target> [seconds]` is not part of `just check` either: it runs one fuzz target of `fuzz/` (60 seconds by default), and needs the nightly of `fuzz/rust-toolchain.toml` and `cargo-fuzz`, and on Windows the AddressSanitizer runtime of Visual Studio on `PATH` ([CONTRIBUTING.md](CONTRIBUTING.md#fuzzing)). CI fuzzes in `.github/workflows/fuzz.yml`, which is not a required check.

`just e2e` is not part of `just check` either: it builds the app and the service, needs [`tauri-driver`](CONTRIBUTING.md#development-setup), downloads msedgedriver, and needs `\\.\pipe\keitora` free and no Keitora app running: it runs the desktop app's end-to-end tests (`apps/desktop/tests/acceptance-e2e/`) with WebdriverIO against a real `keitora-service --console` ([CONTRIBUTING.md](CONTRIBUTING.md#end-to-end-tests-of-the-desktop-app)).

`just msi` is not part of `just check` either: it builds `target/msi/keitora-<version>-x64.msi` from release programs, and needs the .NET SDK of `installer/global.json` and the extension's ids in `KEITORA_CHROME_EXTENSION_ID` and `KEITORA_EDGE_EXTENSION_ID` (32 letters from `a` to `p`; made-up ones do for a test). CI also installs and uninstalls it; never do that on a computer you want to keep ([CONTRIBUTING.md](CONTRIBUTING.md#building-the-msi)). `just beta` builds the beta's `target/extension/keitora-extension-<version>.zip`, to load unpacked, and an MSI that allows only that extension, by the committed id of `extension/beta-key.json` ([CONTRIBUTING.md](CONTRIBUTING.md#building-the-beta)).

`just icons` is not part of `just check` either: after a change to the drawings in `docs/assets/brand/`, it draws the icons of the desktop app and the extension again, which are committed ([docs/ui-stack.md](docs/ui-stack.md#app-icon)).

`just sounds` is not part of `just check` either: after a change to `scripts/build-sounds.mjs`, it makes the desktop app's alarms again, which are committed ([docs/ui-stack.md](docs/ui-stack.md#alarms)).

`just coverage` is separate from `just check`, because it needs [`cargo-llvm-cov`](https://github.com/taiki-e/cargo-llvm-cov) (`cargo install cargo-llvm-cov --locked`). It fails if line coverage of `keitora-core` or `keitora-ipc`, each on its own, is below 90 %, and reports the desktop app's and the extension's coverage with no minimum (`pnpm test:coverage` in each package).

`just check-acceptance-tests <base>` is separate too, because it needs a base: it fails if a commit in `<base>..HEAD` changes acceptance tests (`**/tests/acceptance*`) without a subject starting with `test(`, or changes other files along with them, and it can't pass on a shallow clone. CI runs it on pull requests, from the base's copy of the script. It catches accidental changes; a commit prefix proves nothing about who wrote a commit ([CONTRIBUTING.md](CONTRIBUTING.md#acceptance-tests-change-only-in-test-commits)).

`just npm-dependencies` is separate too, because a new advisory can fail it with no change in the repository: it fails if an npm dependency of the desktop app or the extension has a known advisory.

`just npm-licenses` is not a gate: the npm license check is off as a gate during the MVP, by the maintainer's decision (2026-11-02), and must be analyzed before the first public release. It runs by hand and fails today on `elkjs`, so don't treat that failure as a blocker. `cargo deny` still enforces Rust licenses in `just check`.

CodeQL runs only on GitHub ([`.github/workflows/codeql.yml`](.github/workflows/codeql.yml)). Pin any action to a full commit hash with its version in a comment; GitHub rejects any other `uses:`, and a new third-party action must first be allowed in the repository's settings ([CONTRIBUTING.md](CONTRIBUTING.md#security-checks)).

`lefthook` runs format and lint checks on commit. CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) runs on `windows-latest`, on pull requests to `main` and pushes to it. It uses a pull request's own copy of the workflows, the `justfile` and the scripts, so changes to those are for human review ([CONTRIBUTING.md](CONTRIBUTING.md#what-ci-proves)).
