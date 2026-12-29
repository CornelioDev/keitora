# 0040 — Publish betas from a tag, after an approval, with build provenance

- **Status:** Accepted
- **Date:** 2026-12-29

## Context

A release's MSI installs a service that runs as `SYSTEM`, so whoever can publish one controls the computers of the people who install it. The first beta isn't signed ([ADR-0035](0035-msi-with-wix-and-the-service-s-own-custom-actions.md), T-6.2 comes later), so nothing on the file itself says who made it.

`release-please` runs with a GitHub App that has Contents write. With it, a stolen key could merge a pull request into `main`, tag any commit, and create or edit releases ([#3](https://github.com/CornelioDev/keitora/issues/3)). It could also push any code to the release pull request, which the App writes itself, and wait for the maintainer to merge it. It has no permission to change workflow files. The build runs a lot of third-party code: crates, npm packages, WiX.

## Decision

- **`release-please` only prepares.** With `draft` and `force-tag-creation`, merging the release pull request creates the tag and a draft release. The App's tag starts `.github/workflows/release.yml`.
- **Three jobs, each with the least it needs.** `verify` checks the tag before any code of the repository runs. `build` runs that code, with no secret and read access only. `publish` has write access and runs none of it: it takes the two files, attests them, adds them to the draft and publishes it.
- **The checks are inline in the workflow**, not in scripts of the repository, because the App can tag a commit with any script but can't change a workflow file. They require a `-beta.n` tag, which holds the [release gate](../workflow.md#release-gate); a commit on `main`; the tag's version in `Cargo.toml`; and the rulesets on `main` and on the tags.
- **The tagged commit may only be a release.** It must have one parent and modify exactly the six files that `release-please` changes. The four that are part of the build must be the parent's, byte for byte, with the new version in place of the project's own. So code hidden in the release pull request is never built, attested or published, even if the maintainer merges it by mistake.
- **The maintainer's approval publishes.** `publish` uses the environment `release`, with the maintainer as required reviewer. `verify` fails if it has none, as GitHub creates a missing environment with no protection. The files can be downloaded and tried before approving, and are the ones published.
- **Files go in while the release is a draft**, and GitHub's SHA-256 of each must be the attested file's right before it is published, and still right after, or the run fails. With Immutable Releases on, they can't change afterwards.
- **Provenance with `actions/attest`**: anyone can check with `gh attestation verify` that a file comes from this workflow and tag.
- **Run by hand, the workflow is a dry run** that never publishes, to test changes to it.
- **WiX must be signed by nuget.org as a package of `wixtoolset`** (`installer/nuget.config`), and the .NET SDK is pinned to 10.0.4xx (`installer/global.json`) ([#311](https://github.com/CornelioDev/keitora/issues/311)). `dotnet tool restore` checks a signature only if the source itself says that it signs its packages, so `scripts/build-msi.mjs` restores WiX into a new folder at each build, and runs `dotnet nuget verify` on the package before running what came out of it.

## Alternatives considered

- **Build in `release-please.yml`, when it says that it released.** One workflow less, but the build would run next to the App's key.
- **Publish at once when the release pull request is merged.** One step less, but nobody could try the real files first, and a stolen App key could publish through the workflow by tagging a commit of `main`.
- **`dotnet`'s own check only, or a SHA-512 of the package.** The first depends on what the source says about itself. The second is as strict, but changes with every update and says nothing about who made the package.
- **Wait for a signing certificate.** The beta comes first, by the maintainer's decision (2026-12-28). An attestation is free and doesn't need one, but Windows doesn't look at it.

## Consequences

- A release takes two actions of the maintainer: merging the pull request and approving the run. Agents must do neither; with the maintainer's token, nothing stops them.
- It depends on repository settings that no file here holds: the `main updates` ruleset, the `release` environment and Immutable Releases ([CONTRIBUTING.md](../../CONTRIBUTING.md#what-the-repository-needs)). The workflow checks the reviewer and the rules, but GitHub doesn't show it who can bypass them. It only finds out that Immutable Releases is off after publishing, and then fails.
- A version whose build is rejected is spent, since `v*` tags can't be deleted.
- Going stable needs a change to the workflow, on purpose. So does any other file that `release-please` is told to update, or a different layout of the lines with the version.
- Each build of the MSI downloads WiX again.
- Two builds of a commit give different MSIs, so nobody can reproduce the published one; the attestation is what ties it to its source.
- An update of WiX signed with a newer certificate of nuget.org, whose current one ends in May 2027, needs its fingerprint added.
- Only the first release can confirm what depends on GitHub: that the App's tag starts the workflow, that the job's token can read the environment and the draft, and that publishing the draft keeps its tag and makes it immutable at once. A failure in any of them publishes nothing or fails the run.
- Not confirmed either: that GitHub refuses, for lack of the `workflows` permission, when the App tags or pushes a commit whose workflow files differ, for example one from a fork's pull request. If it didn't, a stolen key could run a changed `release.yml` from such a tag, without these checks or the approval, and with a valid attestation.
