<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The Settings screen (docs/ui-stack.md, "MVP screens", 7; mockup
  docs/assets/mockups/07-settings.png): the Timer and Behavior cards on the
  left, the Browser extension and Blocking service cards on the right.

  Timer: the default preset, read with `get_settings`, in four number
  fields. Save checks each one against the service's ranges
  (`PRESET_LIMITS`), with VeeValidate and validation functions (ADR-0022),
  and sends only a valid preset with `update_settings`. A value out of
  range stays as typed, with a message under it. If the service refuses,
  the message says so and the typed values stay. A new default from the
  service replaces the fields only while they hold no unsaved change.

  Behavior: the check for new versions is the answer the app asked for
  (UpdateNotices.vue), off until it is yes. Launch at login is Windows' own
  setting, read and changed
  through Rust (useLaunchAtLogin) and kept nowhere in the app; a failed
  change is announced and the switch shows what Windows has again. The
  alarm, strict mode by default, the language and the theme stay in the app
  (src/stores/preferences.ts) and apply at once; nothing is sent to the
  service. The alarm reaches Rust, which plays it, through useNotifications,
  and the button next to it plays it now. Strict by default only turns the
  Timer page's strict switch on: a strict start is still confirmed there.

  Browser extension: one row per supported browser with its extension's
  status (useExtensionStatus, T-4.6), and what happens to a browser
  without it during a focus.

  Blocking service: whether the service answers (useServiceStatus), and
  the service's setting that makes strict sessions also close Task Manager
  and the service management tools (T-5.6). It is one of the settings
  `get_settings` reads, so a change is sent at once with `update_settings`,
  with the rest of the stored settings, and kept nowhere in the app. Strict
  mode doesn't lock it: the service reads it when a strict session starts,
  so a change only reaches the next one. A refused change is announced and
  the switch shows the stored value again.

  Select triggers: what a trigger shows goes inside `SelectValue`, as on
  the Timer page (TimerPage.vue, "Select triggers"): without it, the open
  list is placed outside the window.
-->
<script setup lang="ts">
import { GlobeIcon, PlayIcon } from "@lucide/vue";
import { useForm } from "vee-validate";
import { computed, ref, useId, watch } from "vue";
import { useI18n } from "vue-i18n";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardHeader } from "@/components/ui/card";
import {
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from "@/components/ui/form";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import {
  EXTENSION_STATUS_KEY,
  useExtensionStatus,
  type ShownExtensionState,
} from "@/composables/useExtensionStatus";
import { useLaunchAtLogin } from "@/composables/useLaunchAtLogin";
import {
  SERVICE_STATUS_DOT,
  useServiceStatus,
} from "@/composables/useServiceStatus";
import { useSettings } from "@/composables/useSettings";
import { errorCode } from "@/composables/useStartSession";
import { preferredLanguages } from "@/i18n";
import {
  ALARMS,
  isAlarm,
  isLanguagePreference,
  isThemePreference,
  LANGUAGE_PREFERENCES,
  localeFor,
  THEME_PREFERENCES,
} from "@/lib/preferences";
import {
  isWithinLimits,
  PRESET_LIMITS,
  wholeNumber,
  type PresetField,
} from "@/lib/presets";
import { playAlarm } from "@/services/ipc";
import type { PomodoroPreset } from "@/services/types";
import { usePreferencesStore } from "@/stores/preferences";

const { t, locale } = useI18n({ useScope: "global" });
const {
  data: settings,
  isPending: settingsPending,
  updateSettings,
} = useSettings();
const preferences = usePreferencesStore();
const serviceStatus = useServiceStatus();
const extensionRows = useExtensionStatus();
const {
  enabled: launchAtLogin,
  failure: launchAtLoginFailure,
  setEnabled: setLaunchAtLogin,
} = useLaunchAtLogin();

/** Ids that tie the labels and explanations to their controls. */
const ids = {
  launchAtLoginLabel: useId(),
  launchAtLoginDescription: useId(),
  alarmLabel: useId(),
  alarmDescription: useId(),
  updatesLabel: useId(),
  updatesDescription: useId(),
  strictLabel: useId(),
  strictDescription: useId(),
  languageLabel: useId(),
  themeLabel: useId(),
  systemToolsLabel: useId(),
  systemToolsDescription: useId(),
};

// --- Browser extension ---------------------------------------------------------

/**
 * The badge of each extension status: the break color while it is active,
 * strict's while site access is withheld and the primary red while it is
 * inactive, in their text shades so that they keep a 4.5:1 contrast.
 */
const EXTENSION_BADGE: Readonly<Record<ShownExtensionState, string>> = {
  active: "bg-break/10 text-break-text",
  no_site_access: "bg-strict/10 text-strict-text",
  inactive: "bg-primary/10 text-primary-text",
  unknown: "bg-muted text-foreground/65",
};

// --- Timer -------------------------------------------------------------------

/** The fields in the mockup's order, two per row, and their labels. */
const FIELDS: readonly { name: PresetField; label: string }[] = [
  { name: "focus_min", label: "settings.timer.focus" },
  { name: "cycles", label: "settings.timer.cycles" },
  { name: "short_break_min", label: "settings.timer.shortBreak" },
  { name: "long_break_min", label: "settings.timer.longBreak" },
];

/** What the fields hold: numbers, or whatever was typed. */
type PresetForm = Record<PresetField, unknown>;

/**
 * The validation function of a field: `true` for a whole number in its
 * range, or why not. The message is looked up when the value is checked,
 * so it follows the app's language.
 */
function inRange(field: PresetField): (value: unknown) => true | string {
  return (value) =>
    isWithinLimits(field, value) ||
    t("settings.timer.outOfRange", { ...PRESET_LIMITS[field] });
}

/**
 * Each field's validation function. They are given to each field
 * (`FormField`'s `rules`) rather than to `useForm` as a
 * `validationSchema`: VeeValidate batches a form-wide schema's runs 5 ms
 * apart, while a field's own rules run at once, so a refused value shows
 * its message as soon as it is checked.
 */
const RULES: Readonly<Record<PresetField, (value: unknown) => true | string>> =
  {
    focus_min: inRange("focus_min"),
    short_break_min: inRange("short_break_min"),
    long_break_min: inRange("long_break_min"),
    cycles: inRange("cycles"),
  };

const { handleSubmit, resetForm, meta } = useForm<PresetForm>();

/** The default preset the service has, once it answered. */
const savedPreset = computed(() => settings.value?.default_preset);

// The fields show the service's default, and a new one when it changes
// (another window, or a save), unless they hold changes not saved yet.
watch(
  savedPreset,
  (preset) => {
    if (preset !== undefined && !meta.value.dirty) {
      resetForm({ values: { ...preset } });
    }
  },
  { immediate: true },
);

/** Whether `update_settings` is on its way. */
const saving = ref(false);
/** Whether the last save succeeded (shown until the fields change). */
const saved = ref(false);
/** Why the last save failed, translated. */
const saveError = ref<string | null>(null);

/**
 * The message key, under `settings.timer.saveErrors` or
 * `settings.service.systemToolsErrors`, for a failure.
 */
function saveErrorKey(error: unknown): string {
  switch (errorCode(error)) {
    case "service_unavailable":
      return "serviceUnavailable";
    case "validation":
      return "refused";
    default:
      return "other";
  }
}

/** The preset the fields hold, or null if one isn't a whole number. */
function presetFrom(values: PresetForm): PomodoroPreset | null {
  const focus = wholeNumber(values.focus_min);
  const short = wholeNumber(values.short_break_min);
  const long = wholeNumber(values.long_break_min);
  const cycles = wholeNumber(values.cycles);
  if (focus === null || short === null || long === null || cycles === null) {
    return null;
  }
  return {
    focus_min: focus,
    short_break_min: short,
    long_break_min: long,
    cycles,
  };
}

const onSubmit = handleSubmit(async (values) => {
  const current = settings.value;
  const preset = presetFrom(values);
  if (saving.value || current === undefined || preset === null) return;
  saving.value = true;
  saved.value = false;
  saveError.value = null;
  try {
    // The whole settings object, so that nothing else in it changes.
    await updateSettings({ ...current, default_preset: preset });
    resetForm({ values: { ...preset } });
    saved.value = true;
  } catch (error) {
    saveError.value = t(`settings.timer.saveErrors.${saveErrorKey(error)}`);
  } finally {
    saving.value = false;
  }
});

// --- Blocking service ----------------------------------------------------------

/** The value just chosen for the system tools, while it is being sent. */
const systemToolsChoice = ref<boolean | null>(null);
/** Why the last change of the system tools failed, translated. */
const systemToolsError = ref<string | null>(null);

/** What the switch shows: the value being sent, or else the stored one. */
const blockSystemTools = computed(
  () => systemToolsChoice.value ?? settings.value?.block_system_tools ?? false,
);

/**
 * Sends the system tools setting with the rest of the stored settings. On
 * a refusal the switch goes back to the stored value, with a message.
 */
async function onBlockSystemTools(value: boolean): Promise<void> {
  const current = settings.value;
  if (current === undefined || systemToolsChoice.value !== null) return;
  systemToolsChoice.value = value;
  systemToolsError.value = null;
  try {
    // The whole settings object, so that nothing else in it changes.
    await updateSettings({ ...current, block_system_tools: value });
  } catch (error) {
    systemToolsError.value = t(
      `settings.service.systemToolsErrors.${saveErrorKey(error)}`,
    );
  } finally {
    systemToolsChoice.value = null;
  }
}

// --- Behavior ----------------------------------------------------------------

/** Asks Windows to start the app at login, or to stop doing so. */
function onLaunchAtLogin(value: boolean): void {
  void setLaunchAtLogin(value);
}

/** Turns the check for new versions on or off. */
function onUpdateCheck(value: boolean): void {
  preferences.setUpdateCheck(value ? "on" : "off");
}

/** Keeps an alarm choice (useNotifications gives it to Rust). */
function onAlarmChosen(value: unknown): void {
  if (isAlarm(value)) preferences.setAlarm(value);
}

/** Plays the chosen alarm now. */
function onPlayAlarm(): void {
  playAlarm(preferences.alarm).catch(() => {
    // Nothing else depends on it, and the button can be pressed again.
  });
}

/** Turns strict mode by default on or off; the Timer page follows it. */
function onStrictByDefault(value: boolean): void {
  preferences.setStrictByDefault(value);
}

/** Keeps a language choice and switches the app's text to it at once. */
function onLanguageChosen(value: unknown): void {
  if (!isLanguagePreference(value)) return;
  preferences.setLanguage(value);
  locale.value = localeFor(value, preferredLanguages(navigator));
}

/** Keeps a theme choice; the app shell applies it at once. */
function onThemeChosen(value: unknown): void {
  if (isThemePreference(value)) preferences.setTheme(value);
}
</script>

<template>
  <div class="flex flex-col gap-8">
    <h1 class="font-heading text-2xl font-semibold">
      {{ t("screens.settings") }}
    </h1>

    <div class="grid items-start gap-6 lg:grid-cols-2">
      <div class="flex flex-col gap-6">
        <Card class="px-2 py-6">
          <CardHeader>
            <h2 class="font-heading text-lg font-semibold">
              {{ t("settings.timer.title") }}
            </h2>
          </CardHeader>
          <CardContent>
            <p
              v-if="savedPreset === undefined && settingsPending"
              class="text-muted-foreground"
            >
              {{ t("settings.timer.loading") }}
            </p>
            <p
              v-else-if="savedPreset === undefined"
              class="text-muted-foreground"
            >
              {{ t("settings.timer.unavailable") }}
            </p>
            <form
              v-else
              class="flex flex-col gap-5"
              novalidate
              @submit="onSubmit"
            >
              <div class="grid items-start gap-4 sm:grid-cols-2">
                <FormField
                  v-for="field in FIELDS"
                  v-slot="{ componentField }"
                  :key="field.name"
                  :name="field.name"
                  :rules="RULES[field.name]"
                >
                  <FormItem>
                    <FormLabel class="text-muted-foreground font-normal">
                      {{ t(field.label) }}
                    </FormLabel>
                    <FormControl>
                      <Input
                        v-bind="componentField"
                        type="number"
                        inputmode="numeric"
                        step="1"
                        :min="PRESET_LIMITS[field.name].min"
                        :max="PRESET_LIMITS[field.name].max"
                        class="h-10 text-base"
                      />
                    </FormControl>
                    <FormMessage />
                  </FormItem>
                </FormField>
              </div>

              <div class="flex flex-wrap items-center gap-3">
                <Button
                  type="submit"
                  class="aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
                  :aria-disabled="saving ? 'true' : undefined"
                >
                  {{ t("settings.timer.save") }}
                </Button>
                <p
                  v-if="saveError !== null"
                  role="alert"
                  class="text-destructive text-sm"
                >
                  {{ saveError }}
                </p>
                <p
                  v-else-if="saved && !meta.dirty"
                  role="status"
                  class="text-muted-foreground text-sm"
                >
                  {{ t("settings.timer.saved") }}
                </p>
              </div>
            </form>
          </CardContent>
        </Card>

        <Card class="px-2 py-6">
          <CardHeader>
            <h2 class="font-heading text-lg font-semibold">
              {{ t("settings.behavior.title") }}
            </h2>
          </CardHeader>
          <CardContent class="flex flex-col gap-6">
            <div class="flex flex-col gap-2">
              <div class="flex items-start justify-between gap-4">
                <div class="flex min-w-0 flex-col gap-1">
                  <p :id="ids.launchAtLoginLabel" class="font-medium">
                    {{ t("settings.behavior.launchAtLogin") }}
                  </p>
                  <p
                    :id="ids.launchAtLoginDescription"
                    class="text-muted-foreground"
                  >
                    {{ t("settings.behavior.launchAtLoginDescription") }}
                  </p>
                </div>
                <Switch
                  :model-value="launchAtLogin ?? false"
                  :disabled="launchAtLogin === null"
                  :aria-labelledby="ids.launchAtLoginLabel"
                  :aria-describedby="ids.launchAtLoginDescription"
                  class="mt-0.5"
                  @update:model-value="onLaunchAtLogin"
                />
              </div>
              <p
                v-if="launchAtLoginFailure !== null"
                role="alert"
                class="text-destructive text-sm"
              >
                {{
                  t(
                    launchAtLoginFailure === "read"
                      ? "settings.behavior.launchAtLoginReadError"
                      : "settings.behavior.launchAtLoginError",
                  )
                }}
              </p>
            </div>

            <div class="flex items-start justify-between gap-4">
              <div class="flex min-w-0 flex-col gap-1">
                <p :id="ids.updatesLabel" class="font-medium">
                  {{ t("settings.behavior.updateCheck") }}
                </p>
                <p :id="ids.updatesDescription" class="text-muted-foreground">
                  {{ t("settings.behavior.updateCheckDescription") }}
                </p>
              </div>
              <Switch
                :model-value="preferences.updateCheck === 'on'"
                :aria-labelledby="ids.updatesLabel"
                :aria-describedby="ids.updatesDescription"
                class="mt-0.5"
                @update:model-value="onUpdateCheck"
              />
            </div>

            <div class="flex items-start justify-between gap-4">
              <div class="flex min-w-0 flex-col gap-1">
                <p :id="ids.strictLabel" class="font-medium">
                  {{ t("settings.behavior.strictByDefault") }}
                </p>
                <p :id="ids.strictDescription" class="text-muted-foreground">
                  {{ t("settings.behavior.strictByDefaultDescription") }}
                </p>
              </div>
              <Switch
                :model-value="preferences.strictByDefault"
                :aria-labelledby="ids.strictLabel"
                :aria-describedby="ids.strictDescription"
                class="mt-0.5"
                @update:model-value="onStrictByDefault"
              />
            </div>

            <div class="flex flex-col gap-2">
              <Label :id="ids.alarmLabel" as="span">
                {{ t("settings.behavior.alarm") }}
              </Label>
              <div class="flex items-center gap-2">
                <Select
                  :model-value="preferences.alarm"
                  @update:model-value="onAlarmChosen"
                >
                  <SelectTrigger
                    :aria-labelledby="ids.alarmLabel"
                    :aria-describedby="ids.alarmDescription"
                    class="min-w-0 flex-1 data-[size=default]:h-10"
                  >
                    <!-- SelectValue is required: see "Select triggers" above. -->
                    <SelectValue>
                      {{ t(`settings.alarms.${preferences.alarm}`) }}
                    </SelectValue>
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem
                      v-for="choice in ALARMS"
                      :key="choice"
                      :value="choice"
                    >
                      {{ t(`settings.alarms.${choice}`) }}
                    </SelectItem>
                  </SelectContent>
                </Select>
                <Button
                  variant="outline"
                  size="icon"
                  class="size-10"
                  :aria-label="t('settings.behavior.playAlarm')"
                  :disabled="preferences.alarm === 'none'"
                  @click="onPlayAlarm"
                >
                  <PlayIcon aria-hidden="true" />
                </Button>
              </div>
              <p :id="ids.alarmDescription" class="text-muted-foreground">
                {{ t("settings.behavior.alarmDescription") }}
              </p>
            </div>

            <div class="flex flex-col gap-2">
              <Label :id="ids.languageLabel" as="span">
                {{ t("settings.behavior.language") }}
              </Label>
              <Select
                :model-value="preferences.language"
                @update:model-value="onLanguageChosen"
              >
                <SelectTrigger
                  :aria-labelledby="ids.languageLabel"
                  class="w-full data-[size=default]:h-10"
                >
                  <!-- SelectValue is required: see "Select triggers" above. -->
                  <SelectValue>
                    {{ t(`settings.languages.${preferences.language}`) }}
                  </SelectValue>
                </SelectTrigger>
                <SelectContent>
                  <SelectItem
                    v-for="choice in LANGUAGE_PREFERENCES"
                    :key="choice"
                    :value="choice"
                  >
                    {{ t(`settings.languages.${choice}`) }}
                  </SelectItem>
                </SelectContent>
              </Select>
            </div>

            <div class="flex flex-col gap-2">
              <Label :id="ids.themeLabel" as="span">
                {{ t("settings.behavior.theme") }}
              </Label>
              <Select
                :model-value="preferences.theme"
                @update:model-value="onThemeChosen"
              >
                <SelectTrigger
                  :aria-labelledby="ids.themeLabel"
                  class="w-full data-[size=default]:h-10"
                >
                  <!-- SelectValue is required: see "Select triggers" above. -->
                  <SelectValue>
                    {{ t(`settings.themes.${preferences.theme}`) }}
                  </SelectValue>
                </SelectTrigger>
                <SelectContent>
                  <SelectItem
                    v-for="choice in THEME_PREFERENCES"
                    :key="choice"
                    :value="choice"
                  >
                    {{ t(`settings.themes.${choice}`) }}
                  </SelectItem>
                </SelectContent>
              </Select>
            </div>
          </CardContent>
        </Card>
      </div>

      <div class="flex flex-col gap-6">
        <Card class="px-2 py-6">
          <CardHeader>
            <h2 class="font-heading text-lg font-semibold">
              {{ t("settings.browsers.title") }}
            </h2>
          </CardHeader>
          <CardContent class="flex flex-col gap-4">
            <ul class="divide-border flex flex-col divide-y" aria-live="polite">
              <template v-for="row in extensionRows" :key="row.browser">
                <li
                  class="flex items-center justify-between gap-4 py-3 first:pt-0 last:pb-0"
                >
                  <span class="flex min-w-0 items-center gap-3 text-base">
                    <GlobeIcon
                      class="text-muted-foreground size-5 shrink-0"
                      aria-hidden="true"
                    />
                    <span>{{ t(`extension.browsers.${row.browser}`) }}</span>
                  </span>
                  <Badge class="shrink-0" :class="EXTENSION_BADGE[row.status]">
                    {{
                      t(`extension.status.${EXTENSION_STATUS_KEY[row.status]}`)
                    }}
                  </Badge>
                </li>
              </template>
            </ul>
            <p class="text-muted-foreground">
              {{ t("settings.browsers.description") }}
            </p>
          </CardContent>
        </Card>

        <Card class="px-2 py-6">
          <CardHeader>
            <h2 class="font-heading text-lg font-semibold">
              {{ t("settings.service.title") }}
            </h2>
          </CardHeader>
          <CardContent class="flex flex-col gap-6">
            <div class="flex flex-col gap-1">
              <p class="text-muted-foreground">
                {{ t("settings.service.status") }}
              </p>
              <p class="flex items-center gap-2 text-base">
                <span
                  class="size-2 shrink-0 rounded-full"
                  :class="SERVICE_STATUS_DOT[serviceStatus]"
                  aria-hidden="true"
                />
                <span>{{ t(`settings.service.${serviceStatus}`) }}</span>
              </p>
            </div>

            <div class="flex flex-col gap-2">
              <div class="flex items-start justify-between gap-4">
                <div class="flex min-w-0 flex-col gap-1">
                  <p :id="ids.systemToolsLabel" class="font-medium">
                    {{ t("settings.service.blockSystemTools") }}
                  </p>
                  <p
                    :id="ids.systemToolsDescription"
                    class="text-muted-foreground"
                  >
                    {{ t("settings.service.blockSystemToolsDescription") }}
                  </p>
                </div>
                <Switch
                  :model-value="blockSystemTools"
                  :aria-labelledby="ids.systemToolsLabel"
                  :aria-describedby="ids.systemToolsDescription"
                  class="mt-0.5"
                  @update:model-value="onBlockSystemTools"
                />
              </div>
              <p
                v-if="systemToolsError !== null"
                role="alert"
                class="text-destructive text-sm"
              >
                {{ systemToolsError }}
              </p>
            </div>
          </CardContent>
        </Card>
      </div>
    </div>
  </div>
</template>
