# Native messaging manifests

Templates of the native messaging host manifests that tell Chrome and Edge (and Brave, which reads Chrome's registry key)
how to start `keitora-nmh.exe` and which extension may talk to it
([ADR-0004](../../docs/adr/0004-native-messaging-bridge.md)):

- `chrome.json` for Google Chrome, and `edge.json` for Microsoft Edge, whose
  store gives the extension a different id.
- `__EXTENSION_ID__` stands for the extension's id. `just msi` replaces
  it with the extension's id in that store, from
  `KEITORA_CHROME_EXTENSION_ID` or `KEITORA_EDGE_EXTENSION_ID`;
  `allowed_origins` never holds a wildcard.
- `just beta` puts the same id in both: that of
  [`extension/beta-key.json`](../../extension/beta-key.json), which the
  beta's unpacked extension has in every browser
  ([ADR-0039](../../docs/adr/0039-fixed-id-and-zip-for-the-beta-s-unpacked-extension.md)).
- `path` is relative to the manifest, which Chrome and Edge allow on
  Windows, so the manifest goes in the same folder as `keitora-nmh.exe`.

The MSI installs them in `Program Files\Keitora` and points Chrome's and Edge's
keys under `HKEY_LOCAL_MACHINE` at them ([`keitora.wxs`](../keitora.wxs),
[ADR-0035](../../docs/adr/0035-msi-with-wix-and-the-service-s-own-custom-actions.md)).

For development, `installer/dev/register-nmh.ps1` writes a manifest of its
own for an unpacked extension instead (CONTRIBUTING.md).
