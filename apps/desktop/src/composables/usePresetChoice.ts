// SPDX-License-Identifier: MIT OR Apache-2.0

import { computed, ref } from "vue";

import {
  BUILT_IN_PRESETS,
  samePreset,
  type BuiltInPresetId,
} from "@/lib/presets";
import type { PomodoroPreset } from "@/services/types";

import { useSettings } from "./useSettings";

/** One entry of the preset select. */
export interface PresetOption {
  /** Tells the options apart: a built-in preset's id, or `default`. */
  key: string;
  /** The built-in preset this option is, if it is one. */
  builtIn?: BuiltInPresetId;
  /** Whether this is the user's default preset (from the settings). */
  isDefault: boolean;
  preset: PomodoroPreset;
}

/** The key of the user's default preset when it is no built-in one. */
const DEFAULT_KEY = "default";

/**
 * The presets the Timer page offers, and the one chosen for the next
 * session: the user's default preset from the settings, chosen until the
 * user picks another, then the built-in ones. A default equal to a built-in
 * preset is listed once, as that built-in preset marked as the default.
 *
 * Choosing a preset only affects the next session; it never saves the
 * settings (the Settings page, T-3.9, does that).
 */
export function usePresetChoice() {
  const settings = useSettings();
  /** What the user picked, or null to follow their default. */
  const picked = ref<string | null>(null);

  const options = computed<PresetOption[]>(() => {
    const userDefault = settings.data.value?.default_preset;
    const builtIns: PresetOption[] = BUILT_IN_PRESETS.map((entry) => ({
      key: entry.id,
      builtIn: entry.id,
      isDefault:
        userDefault !== undefined && samePreset(userDefault, entry.preset),
      preset: entry.preset,
    }));
    if (userDefault === undefined || builtIns.some((o) => o.isDefault)) {
      return builtIns;
    }
    return [
      { key: DEFAULT_KEY, isDefault: true, preset: userDefault },
      ...builtIns,
    ];
  });

  /**
   * The chosen option: the one picked if it still exists, else the user's
   * default, else (without settings) the first built-in preset.
   */
  const selected = computed<PresetOption>(() => {
    const all = options.value;
    // BUILT_IN_PRESETS is never empty, so neither is `all`.
    return (
      all.find((o) => o.key === picked.value) ??
      all.find((o) => o.isDefault) ??
      all[0]
    );
  });

  /**
   * Whether the settings have answered (or failed to), so that the chosen
   * preset no longer changes on its own when they arrive.
   */
  const ready = computed(() => !settings.isPending.value);

  /** Picks the option with this key for the next session. */
  function select(key: string): void {
    picked.value = key;
  }

  return { options, selected, ready, select };
}
