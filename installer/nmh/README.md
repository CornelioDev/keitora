# Native messaging manifests

Templates of the native messaging host manifests that tell Chrome and Edge (and Brave, which reads Chrome's registry key)
how to start `keitora-nmh.exe` and which extension may talk to it
([ADR-0004](../../docs/adr/0004-native-messaging-bridge.md)):

- `chrome.json` for Google Chrome, and `edge.json` for Microsoft Edge, whose
  store gives the extension a different id.
- `__EXTENSION_ID__` stands for the extension's id. The installer replaces
  it with the published extension's id; `allowed_origins` never holds a
  wildcard.
- `path` is relative to the manifest, which Chrome and Edge allow on
  Windows, so the manifest goes in the same folder as `keitora-nmh.exe`.

For development, `installer/dev/register-nmh.ps1` writes a manifest of its
own for an unpacked extension instead (CONTRIBUTING.md).
