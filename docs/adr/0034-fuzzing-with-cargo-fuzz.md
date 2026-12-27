# 0034 — Fuzz the parsers with cargo-fuzz, in a workspace of their own

- **Status:** Accepted
- **Date:** 2026-12-24

## Context

The service runs as `SYSTEM` and reads every frame a user-level process writes to its pipe; the native messaging host reads whatever the browser, and so the extension, writes to its stdin. Both parse those bytes with `keitora-ipc` (ADR-0014), and the host first with its own length-prefixed framing (ADR-0004). The unit and acceptance tests check the cases someone thought of; a fuzzer looks for the ones nobody did: a panic is a denial of service of the service (docs/threat-model.md), and a frame that decodes into something other than what it says could reach the pipe from the browser. The threat model promised fuzzing after the MVP; T-5.9 adds it.

cargo-fuzz drives libFuzzer, which needs a nightly toolchain (`-Zsanitizer`, sanitizer coverage passes). The root workspace pins stable 1.99.1, and `just check` must not change.

## Decision

- **Layout.** cargo-fuzz's standard `fuzz/` at the repository root, as a Cargo workspace of its own: the root `Cargo.toml` lists it in `exclude`, it has its own committed `Cargo.lock`, and `fuzz/rust-toolchain.toml` pins a dated nightly (`nightly-2026-12-15`), which rustup picks inside `fuzz/` only. `libfuzzer-sys` is pinned with `=`, so the libFuzzer that is compiled changes only on purpose. The lock started as a copy of the root one, so the shared dependencies are the versions the product ships. Root `cargo` commands, `cargo deny` and `just check` never see it.
- **Targets**, each checking the invariants that matter, not only that nothing panics:
  - `ipc_frame_reader`: `FrameReader` returns the stream's non-empty lines, whatever reads the stream is split into, and holds exactly the unfinished line.
  - `ipc_decode`: a frame that decodes encodes again to one line within `MAX_FRAME_LEN`, which decodes to the same envelope, and encoding that envelope again gives the same bytes (the encoding is canonical); a rejected frame gets an `error` response that encodes and decodes.
  - `nmh_from_browser`: the host's stdin as a stream of messages. A message is read exactly as its length declares, a length over `MAX_FRAME_LEN` is refused before its body is read, and only `get_state`, `get_blocklist`, `subscribe` and `report_extension` reach the pipe, re-encoded, meaning what the browser sent; any other request is answered `not_permitted` under its id, and the answers survive the host's own framing.
  - `core_site_matcher`: patterns and URLs through the WHATWG and IDNA parsing of the site matcher; an exception without a path beats the same target, and a pattern `check` rejects as `NotASitePattern` blocks nothing.
  - Every run also passes `-malloc_limit_mb=64` (any single allocation over 64 MiB is a crash; the parsers allocate at most a frame, 8 MiB) and `-timeout=10`.
- **keitora-nmh gets a library target.** Its framing (`native`) and routing (`route`) do no I/O of their own, so they move, unchanged, into the package's library, `keitora_nmh_lib`, which the binary uses. keitora-sys and tokio, which only the binary needs, become Windows-only dependencies, so the library builds on Linux. The library has its own name because `cargo doc` skips a binary named like its package's library, which would stop checking the binary's documentation.
- **Seeds and dictionaries.** `fuzz/corpus/<target>/seed-*` holds a few dozen small inputs made from the acceptance fixtures (`wire_v1.json` of keitora-ipc, `site_matcher.json` of keitora-core); `.gitignore` keeps everything else libFuzzer adds there out of Git. `fuzz/dict/ipc.dict` (JSON syntax and the protocol's keys and values) and `fuzz/dict/site.dict` (pieces of URLs) help it past the parsers' first checks.
- **CI cadence.** `.github/workflows/fuzz.yml`, on `ubuntu-latest` (libFuzzer and AddressSanitizer are most reliable there, and no target reaches Windows code): each target for 60 seconds on a pull request that changes `keitora-core`, `keitora-ipc`, `keitora-nmh`, `fuzz/` or the workflow, and for 10 minutes every night and on demand. A crash uploads its input and a minimized copy (`cargo fuzz tmin`); a nightly run uploads its minimized corpus for picking new seeds. cargo-fuzz 0.13.2 is built with `cargo install --locked`, since install-action has no prebuilt one.
- **Not a required check.** The `paths` filter means most pull requests never run it, and a required check that doesn't run keeps a merge waiting forever; a crash it finds is still a bug to fix before merging. A minute also can't promise that a pull request is free of what a longer run would find, which the nightly runs are for.
- **Locally.** `just fuzz <target> [seconds]` runs a target as CI does (CONTRIBUTING.md, "Fuzzing"). On Windows, cargo-fuzz links only with AddressSanitizer, whose runtime DLL comes with Visual Studio's C++ tools.

## Alternatives considered

- **Fuzz targets inside the root workspace** (or `cargo-fuzz` with `cargo +nightly` from the root): the root lock would gain libFuzzer and `cargo deny` would judge it, and anything that builds the whole workspace with stable would try to build the targets.
- **`cargo fuzz` on `windows-latest`:** it works with MSVC's AddressSanitizer, but needs its DLL found and put on `PATH`, runs slower, and nothing fuzzed needs Windows.
- **Structured fuzzing with `arbitrary` on the protocol types:** it would need `Arbitrary` derives in `keitora-ipc`, behind a feature of a pure crate, to reach code that the byte targets plus a dictionary already reach from the wire format, which is what an attacker controls.
- **A required check with no `paths` filter:** every pull request, docs included, would pay for building a nightly toolchain and four targets.
- **`include!`/`#[path]` of keitora-nmh's files from the fuzz crate**, instead of a library target: no change to keitora-nmh, but the fuzzed code would compile as another crate, with paths that break silently when files move.

## Consequences

- A crash in a parser shows up within a day of the change that causes it, or on the pull request itself when it touches those crates.
- Two toolchains to keep current: moving the nightly means changing `fuzz/rust-toolchain.toml`, which the workflow reads, and running each target for a minute. `fuzz/Cargo.lock` doesn't follow the root lock by itself, so the shared dependencies can drift apart until someone refreshes it; CI fails if it no longer matches `fuzz/Cargo.toml`.
- `cargo deny` doesn't check the fuzz workspace. It adds `libfuzzer-sys` (`(MIT OR Apache-2.0) AND NCSA`; libFuzzer is LLVM's), `arbitrary` and `jobserver` (both `MIT OR Apache-2.0`), none of which ships in Keitora. License questions are deferred during the MVP; this one is for the review before the first public release.
- Not fuzzed yet: the parsers that only build on Windows and read what Windows gives the service, `keitora_service::apps::parse_shortcut` (a `.lnk` in a Start Menu folder a user can write) and `keitora_sys`'s `parse_full_dir_info` (#304). They would need a Windows job or a move to a crate that builds elsewhere.
- libFuzzer generates inputs of at most 4 KiB by default, so the paths for frames over 1 or 8 MiB are left to the unit tests.
