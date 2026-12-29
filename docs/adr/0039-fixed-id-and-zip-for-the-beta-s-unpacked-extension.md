# 0039 — A fixed id, from a committed public key, and a zip for the beta's unpacked extension

- **Status:** Accepted
- **Date:** 2026-12-29

## Context

The first beta comes before the extension is in the stores (T-6.3), so people load it unpacked. A browser derives an unpacked extension's id from the `key` in its manifest or, without one, from the path of its folder, which differs on every computer. The MSI's native messaging manifests must name the ids they allow, with no wildcard ([ADR-0004](0004-native-messaging-bridge.md), [ADR-0035](0035-msi-with-wix-and-the-service-s-own-custom-actions.md)). Without a fixed id, the installed host would refuse the beta's extension, and the heartbeat would end the browser in every session with a website.

## Decision

- **`extension/beta-key.json` holds an RSA-2048 public key and the id it gives**, `mpjceoegilmbcicafjmmpcoohglmdpkb`, the same in Chrome, Edge and Brave. The private key was discarded when the pair was made, without being written anywhere: an unpacked extension doesn't need it.
- **The `key` is added only to the manifest inside the zip.** `extension/src/manifest.json` and `extension/dist` stay without it, as that build is also for the stores, which give the extension ids of their own.
- **`scripts/package-extension.mjs` writes `target/extension/keitora-extension-<version>.zip`**, with one folder at the top, so that extracting it gives the folder to load. It refuses a missing build, a key that doesn't give the id, a build that already has a `key`, and a build of another version, and then leaves no zip.
- **The same build gives the same bytes**: sorted names, a fixed date and no compression, whose output could change with the version of Node.js. The extension is so small that compressing it saves little. The script writes the zip itself, so there is no new dependency.
- **`just beta` builds the zip and the MSI together**, and gives the MSI the committed id for both stores, whatever ids the caller has set. `just msi` still takes the ids from the environment, for the stores.

## Alternatives considered

- **Put the `key` in `extension/src/manifest.json`.** Simpler, but the stores' build and the development one would carry it too.
- **Keep the private key, to sign a `.crx`.** Chrome and Edge on Windows don't install a `.crx` from outside their stores without a policy, and it would be a secret to look after.
- **Ask people for the id their browser shows, and write it in the manifests.** An extra step for everyone, as an administrator, and the installer has no dialogs.
- **An npm package or a system tool for the zip.** One more dependency, or output that depends on the computer, for about 50 lines.

## Consequences

- The key isn't a secret, and the id doesn't prove who wrote the extension: anyone can load a changed copy with the same id. The [threat model](../threat-model.md) says what that allows.
- The key must not change during the beta: an extension with another id can't talk to an installed host until the MSI is updated too.
- Since nobody has the private key, no `.crx` can be signed for this id, and the stores' extension will have others. Moving to it (T-6.3) means installing an MSI with the stores' ids and removing the unpacked extension.
- An unpacked extension doesn't update itself: with each beta, people download the zip again.
- Nothing force-installs the beta's extension: the service has no ids to do it with until T-6.3.
- The scripts now need Node.js 22.18 or later, which runs the TypeScript file with the version rule directly.
