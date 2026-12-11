// SPDX-License-Identifier: MIT OR Apache-2.0

import { QueryClient, VueQueryPlugin } from "@tanstack/vue-query";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { createPinia } from "pinia";
import { afterEach, describe, expect, it, vi } from "vitest";
import { h } from "vue";

import App from "./App.vue";
import { createAppI18n } from "./i18n";
import { createAppRouter, DEV_GALLERY_PATH } from "./router";

// The real gallery is covered by the T-0.8 acceptance tests; a stand-in
// keeps this test about App.vue alone.
vi.mock("./dev/ComponentGallery.vue", () => ({
  // Tells lazy routes to take the default export.
  __esModule: true,
  default: { render: () => h("p", { "data-test": "gallery" }) },
}));

// The title bar acts on the Tauri window, which a test has none of.
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({}),
}));

// The Timer page asks the service for its state; here it never answers, so
// the page stays on "checking" and the test is about the shell.
vi.mock("@/services/ipc", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/services/ipc")>()),
  getState: () => new Promise(() => {}),
  getSettings: () => new Promise(() => {}),
  listBlocklists: () => new Promise(() => {}),
  onServiceEvent: () => Promise.resolve(() => {}),
}));

let wrapper: VueWrapper | undefined;

async function mountApp() {
  const router = createAppRouter();
  wrapper = mount(App, {
    attachTo: document.body,
    global: {
      plugins: [
        createAppI18n("en"),
        createPinia(),
        [VueQueryPlugin, { queryClient: new QueryClient() }],
        router,
      ],
    },
  });
  await router.isReady();
  await flushPromises();
  return { router, root: wrapper.element as HTMLElement };
}

afterEach(() => {
  wrapper?.unmount();
  wrapper = undefined;
  document.body.innerHTML = "";
});

describe("App", () => {
  it("shows the shell in development builds", async () => {
    // Vitest builds like `vite dev`: `import.meta.env.DEV` is true.
    expect(import.meta.env.DEV).toBe(true);

    const { router, root } = await mountApp();

    expect(router.currentRoute.value.name).toBe("timer");
    expect(root.querySelector("nav")).not.toBeNull();
    expect(root.querySelector("main h1")?.textContent?.trim()).toBe("Timer");
    expect(root.querySelector('[data-test="gallery"]')).toBeNull();
  });

  it("opens the component gallery inside the shell from the sidebar", async () => {
    const { router, root } = await mountApp();

    // The link and the gallery are both loaded lazily.
    const link = await vi.waitFor(() => {
      const found = root.querySelector<HTMLAnchorElement>(
        `a[href="${DEV_GALLERY_PATH}"]`,
      );
      expect(found).not.toBeNull();
      return found as HTMLAnchorElement;
    });
    link.click();

    await vi.waitFor(() => {
      expect(root.querySelector('main [data-test="gallery"]')).not.toBeNull();
    });
    expect(router.currentRoute.value.path).toBe(DEV_GALLERY_PATH);
    expect(root.querySelector("nav")).not.toBeNull();
  });
});
