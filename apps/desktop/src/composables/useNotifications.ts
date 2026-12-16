// SPDX-License-Identifier: MIT OR Apache-2.0

import { storeToRefs } from "pinia";
import { watch, type WatchHandle } from "vue";
import { useI18n } from "vue-i18n";

import { setNotificationTexts } from "@/services/ipc";
import type { NotificationTexts } from "@/services/types";
import { usePreferencesStore } from "@/stores/preferences";

/**
 * The placeholder Rust fills in with the blocked program's name. The
 * message takes it as a parameter, so each language puts it where it needs
 * it.
 */
const PLACEHOLDERS = { app: "{app}" } as const;

/**
 * Gives the notifications their texts in the app's language, and the
 * "Sound on phase change" choice: once when the calling component is set
 * up, and again whenever the language or the choice changes. Call it once,
 * from the root component's `setup()`.
 *
 * The notifications are shown by Rust, which has no translations
 * (src-tauri/src/notify.rs). If it refuses the texts, it keeps the ones it
 * had, and the app goes on as before.
 */
export function useNotifications(): WatchHandle {
  const { t, locale } = useI18n();
  const { soundOnPhaseChange } = storeToRefs(usePreferencesStore());

  function texts(): NotificationTexts {
    return {
      focus_title: t("notifications.focusTitle"),
      focus_body: t("notifications.focusBody"),
      short_break_title: t("notifications.shortBreakTitle"),
      short_break_body: t("notifications.shortBreakBody"),
      long_break_title: t("notifications.longBreakTitle"),
      long_break_body: t("notifications.longBreakBody"),
      session_complete_title: t("notifications.sessionCompleteTitle"),
      session_complete_body: t("notifications.sessionCompleteBody"),
      app_blocked_title: t("notifications.appBlockedTitle"),
      app_blocked_body: t("notifications.appBlockedBody", PLACEHOLDERS),
    };
  }

  return watch(
    [locale, soundOnPhaseChange],
    ([, sound]) => {
      setNotificationTexts(texts(), sound).catch(() => {
        // Rust keeps its previous texts; nothing else depends on them.
      });
    },
    { immediate: true },
  );
}
