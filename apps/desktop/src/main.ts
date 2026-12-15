// SPDX-License-Identifier: MIT OR Apache-2.0

import { VueQueryPlugin } from "@tanstack/vue-query";
import { createPinia } from "pinia";
import { createApp } from "vue";
import App from "./App.vue";
import {
  createAppI18n,
  preferredLanguages,
  syncDocumentLanguage,
} from "./i18n";
import { localeFor, readPreferences, webStorage } from "./lib/preferences";
import { createAppQueryClient } from "./queryClient";
import { createAppRouter } from "./router";
import "./styles/main.css";

// The app starts in the language chosen in Settings, kept in the webview's
// storage (src/lib/preferences.ts). With System, the default, it is the
// user's language when the app has translations for it (src/i18n.ts), and
// English otherwise.
const { language } = readPreferences(webStorage());
const i18n = createAppI18n(localeFor(language, preferredLanguages(navigator)));

// Pinia holds UI state; vue-query caches the service data (src/composables);
// the router moves between the screens of the shell (src/router).
const app = createApp(App)
  .use(i18n)
  .use(createPinia())
  .use(VueQueryPlugin, { queryClient: createAppQueryClient() })
  .use(createAppRouter());
const stopLanguageSync = syncDocumentLanguage(
  i18n.global.locale,
  document.documentElement,
);
app.onUnmount(stopLanguageSync);
app.mount("#app");
