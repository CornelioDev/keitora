// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * @vitest-environment node
 */

// Acceptance tests for T-3.1: what the webview may do through Tauri once the
// IPC client exists. The frontend is an untrusted client (docs/threat-model.md,
// ADR-0001): it may listen to the service's events, but never emit one, so it
// can't forge `service-event` (ADR-0016's follow-up, security review L1), and
// the content security policy stays as strict as T-0.6 set it (F0 security
// review L4: pin the CSP; no `'unsafe-inline'`).
//
//  - AC-12a the main window may listen to events and stop listening
//    (`core:event:allow-listen`, `core:event:allow-unlisten`: the
//    composables call the function `listen` returns when their scope ends),
//    and may never emit them (no `allow-emit`, `allow-emit-to`, nor a
//    default set that includes them)
//      the_main_window_may_listen_to_events_but_never_emit_them
//  - AC-12b no permission beyond those and T-3.3's four window permissions:
//    no plugin, no default set; an app-command permission, if the app
//    declares its commands' permissions, names one of the IPC commands only
//      the_app_grants_no_permission_beyond_the_approved_ones
//  - AC-12c capabilities apply to the main window only, and never to remote
//    content; they all live in `src-tauri/capabilities/`
//      capabilities_apply_to_the_main_window_only_and_never_to_remote_content
//  - AC-12d the content security policy stays strict: only the app's own
//    files and Tauri's IPC, no inline or evaluated script or style, no
//    plugins, no base or form targets; the global `__TAURI__` object stays
//    off and Tauri keeps adding its hashes to the CSP
//      the_content_security_policy_stays_strict
//      tauri_is_not_exposed_as_a_global_and_keeps_its_csp_hashes
//
// Amended in T-6.20 (opt-in notice of new versions): the webview asks GitHub
// for the published releases, so `connect-src` gains the address of the
// releases list, path included, and nothing else, and reads the app's version with
// `core:app:allow-version`, the one permission added.
//      the_app_may_read_its_version_and_nothing_else_of_the_app_plugin

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

const tauriRoot = join(
  dirname(fileURLToPath(import.meta.url)),
  "..",
  "..",
  "src-tauri",
);

/** T-3.3's title bar permissions, approved by the maintainer. */
const WINDOW_PERMISSIONS = [
  "core:window:allow-close",
  "core:window:allow-minimize",
  "core:window:allow-start-dragging",
  "core:window:allow-toggle-maximize",
];

/** What the frontend needs to receive the service's events. */
const EVENT_PERMISSIONS = [
  "core:event:allow-listen",
  "core:event:allow-unlisten",
];

/** T-6.20: the running app's version, to compare with the releases'. */
const APP_PERMISSIONS = ["core:app:allow-version"];

/** T-6.20: the one destination on the network, for `connect-src` only. */
const GITHUB_RELEASES =
  "https://api.github.com/repos/CornelioDev/keitora/releases";

/** The IPC commands of T-3.1 (one per request of the protocol). */
const COMMANDS = [
  "get_state",
  "start_session",
  "stop_session",
  "pause_session",
  "resume_session",
  "skip_break",
  "list_blocklists",
  "get_blocklist",
  "upsert_blocklist",
  "delete_blocklist",
  "get_settings",
  "update_settings",
  "list_installed_apps",
  "get_history",
  "get_block_events",
];

/** `allow-<command>`, as Tauri names an app command's permission. */
const COMMAND_PERMISSIONS = COMMANDS.map(
  (command) => `allow-${command.replace(/_/g, "-")}`,
);

interface Capability {
  identifier?: string;
  windows?: string[];
  webviews?: string[];
  remote?: unknown;
  local?: boolean;
  permissions?: (string | { identifier?: string })[];
}

interface TauriConfig {
  app?: {
    withGlobalTauri?: boolean;
    security?: {
      csp?: string | Record<string, string | string[]> | null;
      capabilities?: unknown;
      dangerousDisableAssetCspModification?: unknown;
    };
  };
}

function tauriConfig(): TauriConfig {
  return JSON.parse(
    readFileSync(join(tauriRoot, "tauri.conf.json"), "utf8"),
  ) as TauriConfig;
}

/** Every capability file, parsed. */
function capabilities(): { file: string; capability: Capability }[] {
  const directory = join(tauriRoot, "capabilities");
  expect(existsSync(directory), "src-tauri/capabilities should exist").toBe(
    true,
  );
  const found: { file: string; capability: Capability }[] = [];
  for (const entry of readdirSync(directory, {
    withFileTypes: true,
    recursive: true,
  })) {
    if (!entry.isFile()) continue;
    expect(
      entry.name.endsWith(".json"),
      `${entry.name}: capabilities are JSON files (T-0.6)`,
    ).toBe(true);
    const file = join(entry.parentPath, entry.name);
    found.push({
      file: entry.name,
      capability: JSON.parse(readFileSync(file, "utf8")) as Capability,
    });
  }
  expect(found.length, "the app has a capability").toBeGreaterThan(0);
  return found;
}

/** Every permission granted, by identifier. */
function grantedPermissions(): string[] {
  return capabilities().flatMap(({ capability }) =>
    (capability.permissions ?? []).map((permission) =>
      typeof permission === "string"
        ? permission
        : (permission.identifier ?? JSON.stringify(permission)),
    ),
  );
}

/** The CSP's directives, by name, from its string or object form. */
function cspDirectives(): Map<string, string[]> {
  const csp = tauriConfig().app?.security?.csp;
  expect(csp, "tauri.conf.json sets a content security policy").toBeTruthy();
  const directives = new Map<string, string[]>();
  if (typeof csp === "string") {
    for (const part of csp.split(";")) {
      const [name, ...sources] = part.trim().split(/\s+/);
      if (name) directives.set(name.toLowerCase(), sources);
    }
  } else if (csp) {
    for (const [name, value] of Object.entries(csp)) {
      directives.set(
        name.toLowerCase(),
        Array.isArray(value) ? value : value.trim().split(/\s+/),
      );
    }
  }
  return directives;
}

describe("Tauri permissions and CSP (T-3.1)", () => {
  it("the_main_window_may_listen_to_events_but_never_emit_them", () => {
    const granted = grantedPermissions();

    for (const permission of EVENT_PERMISSIONS) {
      expect(
        granted,
        `${permission}: the frontend listens to service-event`,
      ).toContain(permission);
    }
    for (const permission of [
      "core:event:allow-emit",
      "core:event:allow-emit-to",
      "core:event:default",
      "core:default",
    ]) {
      expect(
        granted,
        `${permission} would let the frontend forge service events`,
      ).not.toContain(permission);
    }
  });

  it("the_app_grants_no_permission_beyond_the_approved_ones", () => {
    const allowed = new Set([
      ...WINDOW_PERMISSIONS,
      ...EVENT_PERMISSIONS,
      ...APP_PERMISSIONS,
      ...COMMAND_PERMISSIONS,
    ]);

    for (const permission of grantedPermissions()) {
      expect(
        allowed.has(permission),
        `${permission} is not approved: T-3.1 adds only the two event permissions (and, optionally, one per IPC command)`,
      ).toBe(true);
    }
  });

  it("the_app_may_read_its_version_and_nothing_else_of_the_app_plugin", () => {
    const granted = grantedPermissions();

    expect(granted.filter((name) => name.startsWith("core:app:"))).toEqual(
      APP_PERMISSIONS,
    );
  });

  it("capabilities_apply_to_the_main_window_only_and_never_to_remote_content", () => {
    expect(
      tauriConfig().app?.security?.capabilities,
      "capabilities live in src-tauri/capabilities/, not inline in tauri.conf.json",
    ).toBeUndefined();

    for (const { file, capability } of capabilities()) {
      expect(capability.windows, `${file}: the main window only`).toEqual([
        "main",
      ]);
      for (const webview of capability.webviews ?? []) {
        expect(webview, `${file}: the main webview only`).toBe("main");
      }
      expect(
        capability.remote,
        `${file}: no remote page may use the app's commands`,
      ).toBeUndefined();
      expect(capability.local, `${file}: local content only`).not.toBe(false);
    }
  });

  it("the_content_security_policy_stays_strict", () => {
    const directives = cspDirectives();

    expect(directives.get("default-src")).toEqual(["'self'"]);
    expect(
      [...(directives.get("connect-src") ?? [])].sort(),
      "connections go to Tauri's IPC and the releases list, nowhere else",
    ).toEqual(["'self'", "http://ipc.localhost", GITHUB_RELEASES, "ipc:"]);
    expect(directives.get("object-src")).toEqual(["'none'"]);
    expect(directives.get("base-uri")).toEqual(["'none'"]);
    expect(directives.get("form-action")).toEqual(["'none'"]);
    const scriptSources = directives.get("script-src");
    if (scriptSources !== undefined) {
      expect(scriptSources, "scripts come from the app only").toEqual([
        "'self'",
      ]);
    }

    for (const [name, sources] of directives) {
      for (const source of sources) {
        expect(
          /^'unsafe-|^'wasm-unsafe-eval'$|^\*$/.test(source),
          `${name} ${source}: the CSP allows no inline or evaluated code and no wildcard`,
        ).toBe(false);
        expect(
          /^(https?|wss?):(\/\/)?/i.test(source) &&
            source !== "http://ipc.localhost" &&
            !(name === "connect-src" && source === GITHUB_RELEASES),
          `${name} ${source}: the app loads nothing else from the network`,
        ).toBe(false);
      }
    }
  });

  it("tauri_is_not_exposed_as_a_global_and_keeps_its_csp_hashes", () => {
    const app = tauriConfig().app;

    expect(
      app?.withGlobalTauri,
      "window.__TAURI__ would hand Tauri's API to any script in the page",
    ).not.toBe(true);
    expect(
      app?.security?.dangerousDisableAssetCspModification,
      "Tauri adds the hashes of the app's own scripts and styles to the CSP",
    ).toBeFalsy();
  });
});
