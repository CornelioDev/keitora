// SPDX-License-Identifier: MIT OR Apache-2.0

import { watch, type WatchHandle } from "vue";
import { useI18n } from "vue-i18n";

import { setTrayTexts } from "@/services/ipc";
import type { TrayTexts } from "@/services/types";

/**
 * The placeholders the tray fills in itself, once a second, with the phase's
 * name and the time left. The tooltip messages take them as parameters, so
 * each language puts them where it needs them.
 */
const PLACEHOLDERS = { phase: "{phase}", time: "{time}" } as const;

/**
 * Gives the tray icon its texts in the app's language: once when the
 * calling component is set up, and again whenever the language changes.
 * Call it once, from the root component's `setup()`.
 *
 * The tray is built in Rust, which has no translations
 * (src-tauri/src/tray.rs). If it refuses the texts, it keeps the ones it
 * had, and the app goes on as before.
 */
export function useTray(): WatchHandle {
  const { t, locale } = useI18n();

  function texts(): TrayTexts {
    return {
      open: t("tray.open"),
      stop: t("tray.stop"),
      quit: t("tray.quit"),
      focus: t("phases.focus"),
      short_break: t("phases.shortBreak"),
      long_break: t("phases.longBreak"),
      tooltip: t("tray.tooltip", PLACEHOLDERS),
      tooltip_paused: t("tray.tooltipPaused", PLACEHOLDERS),
      tooltip_idle: t("tray.tooltipIdle"),
    };
  }

  return watch(
    locale,
    () => {
      setTrayTexts(texts()).catch(() => {
        // The tray keeps its previous texts; nothing else depends on them.
      });
    },
    { immediate: true },
  );
}
