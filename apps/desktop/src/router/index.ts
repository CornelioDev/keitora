// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * The app's routes: one per screen of the MVP (docs/ui-stack.md, "Frontend
 * layout"). The window has no address bar, so the router keeps the history
 * in memory instead of in the webview's location.
 *
 * Development builds (`pnpm tauri dev`, `pnpm dev`) add one more route,
 * {@link DEV_GALLERY_PATH}, which shows the component gallery
 * (src/dev/ComponentGallery.vue) inside the shell. Production builds replace
 * `import.meta.env.DEV` with `false`, so the route and the gallery's lazy
 * import are dead code that the bundler drops: what ships has neither.
 */

import {
  createMemoryHistory,
  createRouter,
  type RouteRecordRaw,
  type Router,
} from "vue-router";

import BlocklistsPage from "@/pages/BlocklistsPage.vue";
import HistoryPage from "@/pages/HistoryPage.vue";
import SettingsPage from "@/pages/SettingsPage.vue";
import TimerPage from "@/pages/TimerPage.vue";

/** The screen the app opens on, and where unknown addresses end up. */
const HOME = { name: "timer" } as const;

/** Where development builds show the component gallery. */
export const DEV_GALLERY_PATH = "/dev/gallery";

/** The routes that only development builds have. */
function devRoutes(): RouteRecordRaw[] {
  // Read when the router is created, not when this module loads, so that
  // the build mode is the one in force for each router.
  if (!import.meta.env.DEV) return [];
  return [
    {
      path: DEV_GALLERY_PATH,
      name: "dev-gallery",
      component: () => import("@/dev/ComponentGallery.vue"),
    },
  ];
}

/**
 * Creates the app's router. Each call builds a router of its own, with its
 * own history, so that starting the app twice (src/main.ts, a test) never
 * shares navigation state.
 */
export function createAppRouter(): Router {
  return createRouter({
    history: createMemoryHistory(),
    routes: [
      { path: "/", redirect: HOME },
      { path: "/timer", name: "timer", component: TimerPage },
      { path: "/blocklists", name: "blocklists", component: BlocklistsPage },
      { path: "/history", name: "history", component: HistoryPage },
      { path: "/settings", name: "settings", component: SettingsPage },
      ...devRoutes(),
      // An address that is no screen opens the timer rather than an empty
      // window. The app builds its own links, so this only catches mistakes.
      { path: "/:unknown(.*)*", redirect: HOME },
    ],
  });
}
