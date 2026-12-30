// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-4.2, "Extension service worker: connects to the
// host, receives the active blocklist, applies dynamic `declarativeNetRequest`
// rules (redirect to block page)" (docs/roadmap.md), criterion 1: the
// manifest asks for exactly what that needs, and for nothing that would let a
// web page or another extension reach the worker. The criteria of T-4.2 are
// listed in t4-2-connection.spec.ts.
//
//  - AC-1 manifest permissions are pinned (T-4.3 adds `webNavigation`)
//      asks_for_exactly_the_permissions_the_worker_needs
//      has_host_access_to_http_and_https_sites_only
//      is_not_reachable_from_web_pages_or_other_extensions
//      lets_the_browser_derive_the_extension_id
//      declares_no_other_capability
//      keeps_the_block_page_resources_and_the_content_security_policy
//      keeps_its_service_worker_a_module

import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

const manifest = JSON.parse(
  readFileSync(new URL("../../src/manifest.json", import.meta.url), "utf-8"),
) as Record<string, unknown>;

describe("the manifest of the service worker", () => {
  it("asks_for_exactly_the_permissions_the_worker_needs", () => {
    // `declarativeNetRequestWithHostAccess`, not `declarativeNetRequest`: it
    // redirects only on hosts the extension has access to, and it adds no
    // install warning of its own. `webNavigation` (T-4.3) lets the worker
    // see navigations no request rule sees: a page a site's own service
    // worker serves, `history.pushState` and fragment changes; it sends such
    // a tab to the block page with `tabs.update`, which needs no `tabs`
    // permission.
    expect([...(manifest.permissions as string[])].sort()).toEqual([
      "declarativeNetRequestWithHostAccess",
      "nativeMessaging",
      "webNavigation",
    ]);
  });

  it("has_host_access_to_http_and_https_sites_only", () => {
    expect([...(manifest.host_permissions as string[])].sort()).toEqual([
      "http://*/*",
      "https://*/*",
    ]);
  });

  it("is_not_reachable_from_web_pages_or_other_extensions", () => {
    expect(Object.keys(manifest)).not.toContain("externally_connectable");
  });

  it("lets_the_browser_derive_the_extension_id", () => {
    // No `key`: the development id comes from the path (T-4.1's
    // register-nmh.ps1 takes it), and the store assigns the published one.
    expect(Object.keys(manifest)).not.toContain("key");
  });

  it("declares_no_other_capability", () => {
    expect(Object.keys(manifest).sort()).toEqual([
      "action",
      "background",
      "content_security_policy",
      "default_locale",
      "description",
      "host_permissions",
      "icons",
      "manifest_version",
      "name",
      "permissions",
      "version",
      "web_accessible_resources",
    ]);
  });

  it("keeps_the_block_page_resources_and_the_content_security_policy", () => {
    expect(manifest.web_accessible_resources).toEqual([
      {
        resources: ["block-page/index.html"],
        matches: ["http://*/*", "https://*/*"],
      },
    ]);
    expect(manifest.content_security_policy).toEqual({
      extension_pages: "script-src 'self'; object-src 'self'",
    });
  });

  it("keeps_its_service_worker_a_module", () => {
    expect(manifest.background).toEqual({
      service_worker: "service-worker.js",
      type: "module",
    });
  });
});
