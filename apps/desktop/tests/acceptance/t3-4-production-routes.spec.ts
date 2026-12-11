// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.4, the part folded in from issue #143 ("Show the
// desktop shell in development mode"), decision 10 of the task's brief:
//
//  - AC-10 the component gallery's development-only route is left out of
//    production builds: with `import.meta.env.DEV` false, as `vite build`
//    makes it, the app's router has no route to the gallery, and the old
//    address of a development route lands on the Timer screen like any
//    unknown address
//      a_production_build_has_no_route_to_the_component_gallery
//
// This file sets `import.meta.env.DEV` to false before it loads the router,
// so a router that reads the build mode when its module loads, and not only
// when createAppRouter() runs, is tested in production mode too. That the
// built bundle holds no trace of the gallery is t0-8-dev-only-gallery.spec.ts
// (unchanged); development builds are t3-4-dev-shell.spec.ts.

import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { h, type Component } from "vue";

import { loadRouterModule } from "./support/t3-3-shell";

vi.mock("@tauri-apps/api/core", async () => {
  const { tauri: fake } = await import("./support/t3-2-tauri-fake");
  return { invoke: fake.invoke };
});
vi.mock("@tauri-apps/api/event", async () => {
  const { tauri: fake } = await import("./support/t3-2-tauri-fake");
  return { listen: fake.listen };
});
vi.mock("@tauri-apps/api/window", async () => {
  const { appWindow } = await import("./support/t3-3-shell");
  return { getCurrentWindow: () => appWindow };
});
vi.mock("@tauri-apps/api/webviewWindow", async () => {
  const { appWindow } = await import("./support/t3-3-shell");
  return { getCurrentWebviewWindow: () => appWindow };
});
vi.mock("@/dev/ComponentGallery.vue", () => ({
  __esModule: true,
  default: {
    name: "GalleryStandIn",
    render: () => h("p", { "data-test": "gallery" }, "gallery"),
  },
}));

beforeAll(() => {
  // What `vite build` does: production code sees DEV as false.
  vi.stubEnv("DEV", false);
  vi.stubEnv("PROD", true);
});

afterAll(() => {
  vi.unstubAllEnvs();
});

describe("routes of production builds (T-3.4, #143)", () => {
  it("a_production_build_has_no_route_to_the_component_gallery", async () => {
    expect(import.meta.env.DEV).toBe(false);
    const { default: gallery } =
      (await import("@/dev/ComponentGallery.vue")) as {
        default: Component;
      };
    const { createAppRouter } = await loadRouterModule();
    const router = createAppRouter();

    for (const route of router.getRoutes()) {
      let component: unknown = route.components?.default;
      if (typeof component === "function") {
        const loaded: unknown = await (component as () => Promise<unknown>)();
        component =
          typeof loaded === "object" && loaded !== null && "default" in loaded
            ? (loaded as { default: unknown }).default
            : loaded;
      }
      expect(
        component,
        `${route.path} should not show the component gallery in a production build`,
      ).not.toBe(gallery);
      expect(
        route.path,
        "no development route in a production build",
      ).not.toMatch(/gallery|^\/dev\b/i);
    }

    for (const path of ["/dev/gallery", "/gallery"]) {
      await router.push(path);
      expect(
        router.currentRoute.value.name,
        `${path} is no screen in production: it lands on the timer`,
      ).toBe("timer");
    }
  });
});
