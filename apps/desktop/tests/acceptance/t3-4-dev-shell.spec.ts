// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.4, the part folded in from issue #143 ("Show the
// desktop shell in development mode"), decision 10 of the task's brief:
//
//  - AC-10 development builds (`pnpm tauri dev`, `pnpm dev`) render the real
//    shell (title bar, sidebar, Timer page) instead of only the component
//    gallery, and the gallery moves to a development-only route inside the
//    shell. Production builds still leave the gallery out: their router has
//    no gallery route (t3-4-production-routes.spec.ts) and their bundle
//    doesn't contain it (t0-8-dev-only-gallery.spec.ts, unchanged)
//      a_development_build_shows_the_shell_on_the_timer_page
//      a_development_build_has_a_route_to_the_component_gallery
//
// Vitest builds like `vite dev`, so `import.meta.env.DEV` is true here, as in
// `pnpm tauri dev`. The gallery itself is covered by
// t0-8-component-gallery.spec.ts; a stand-in replaces it here so that these
// tests are about where it is shown, not about what it renders.

import { QueryClient, VueQueryPlugin } from "@tanstack/vue-query";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { h, type Component } from "vue";
import type { RouteRecordNormalized } from "vue-router";

import { createAppI18n } from "@/i18n";

import { IDLE_STATE, SETTINGS, tauri } from "./support/t3-2-tauri-fake";
import {
  NAV_ITEMS,
  WINDOW_CONTROLS,
  cleanupShell,
  installBrowserApis,
  loadRouterModule,
  mainHeading,
  navLink,
  windowControl,
  type Shell,
} from "./support/t3-3-shell";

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
  // Tells defineAsyncComponent() and lazy routes to take the default export.
  __esModule: true,
  default: {
    name: "GalleryStandIn",
    render: () => h("p", { "data-test": "gallery" }, "gallery"),
  },
}));

beforeEach(() => {
  tauri.reset();
  tauri.on("getstate", () => IDLE_STATE);
  tauri.on("getsettings", () => SETTINGS);
  tauri.on("listblocklists", () => ({ items: [], next_offset: null }));
});

let mounted: VueWrapper | undefined;

afterEach(() => {
  mounted?.unmount();
  mounted = undefined;
  cleanupShell();
  vi.clearAllMocks();
});

/** Starts the app as src/main.ts does, without changing the build mode. */
async function mountDevApp(): Promise<Shell> {
  installBrowserApis();
  const { createAppRouter } = await loadRouterModule();
  const router = createAppRouter();
  const i18n = createAppI18n("en");
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  const { default: App } = await import("@/App.vue");
  const host = document.createElement("div");
  document.body.appendChild(host);
  const wrapper = mount(App, {
    attachTo: host,
    global: {
      plugins: [i18n, createPinia(), [VueQueryPlugin, { queryClient }], router],
    },
  });
  mounted = wrapper;
  await router.isReady();
  await flushPromises();
  await flushPromises();
  return { wrapper, host, router, i18n };
}

/** The component a route renders, loading it if the route is lazy. */
async function componentOf(
  route: RouteRecordNormalized,
): Promise<unknown | undefined> {
  const component: unknown = route.components?.default;
  if (typeof component === "function") {
    try {
      const loaded: unknown = await (component as () => Promise<unknown>)();
      if (typeof loaded === "object" && loaded !== null) {
        return "default" in loaded
          ? (loaded as { default: unknown }).default
          : loaded;
      }
    } catch {
      return component;
    }
  }
  return component;
}

describe("the shell in development builds (T-3.4, #143)", () => {
  it("a_development_build_shows_the_shell_on_the_timer_page", async () => {
    expect(import.meta.env.DEV, "Vitest builds like `vite dev`").toBe(true);

    const shell = await mountDevApp();

    for (const control of WINDOW_CONTROLS) {
      windowControl(shell, control);
    }
    for (const item of NAV_ITEMS) {
      navLink(shell, item);
    }
    expect(shell.router.currentRoute.value.name).toBe("timer");
    expect(mainHeading(shell)).toBe("Timer");
    expect(
      shell.host.querySelector('[data-test="gallery"]'),
      "the gallery is no longer what a development build opens on",
    ).toBeNull();
  });

  it("a_development_build_has_a_route_to_the_component_gallery", async () => {
    const { default: gallery } =
      (await import("@/dev/ComponentGallery.vue")) as {
        default: Component;
      };
    const { createAppRouter } = await loadRouterModule();
    const router = createAppRouter();

    const galleryRoutes: string[] = [];
    for (const route of router.getRoutes()) {
      if ((await componentOf(route)) === gallery)
        galleryRoutes.push(route.path);
    }

    expect(
      galleryRoutes,
      "one route of the app's router shows src/dev/ComponentGallery.vue in development builds",
    ).toHaveLength(1);
    expect(
      NAV_ITEMS.map((item) => item.path),
      "the gallery has a route of its own, not one of the four screens",
    ).not.toContain(galleryRoutes[0]);

    const shell = await mountDevApp();
    await shell.router.push(galleryRoutes[0]);
    await flushPromises();
    await flushPromises();

    expect(
      shell.host.querySelector("main [data-test='gallery']"),
      "the gallery opens inside the shell's main area",
    ).not.toBeNull();
    for (const control of WINDOW_CONTROLS) {
      windowControl(shell, control);
    }
  });
});
