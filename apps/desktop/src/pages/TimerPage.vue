<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The Timer screen (docs/ui-stack.md, "MVP screens", 1 and 3). At rest
  (mockup docs/assets/mockups/01-timer-idle.png): the ring with the coming
  focus, a summary of the preset's phases, and the choices for the next
  session (blocklist, preset, strict mode) above Start. While a session
  runs, the same route shows it instead (timer/ActiveSession.vue).

  The choices only show once the service has said that no session runs
  (`phase: "idle"`); while a session runs, or while its state is unknown,
  nothing here can start one.

  Start sends `start_session` with the chosen blocklist and preset and no
  lock. First it asks the service which open apps that session would close
  at once: if there are any, it opens a warning that names them
  (timer/CloseAppsDialog.vue), and only confirming there starts the
  session it was about. The answer has 2 seconds: without one, the session
  starts, as the warning is a notice, not a rule (T-6.18, ADR-0042). If a
  session started or the choices changed meanwhile, nothing is sent.

  With strict mode on, Start sends nothing: a strict session can't be
  undone, so Start opens its confirmation (timer/StrictConfirmDialog.vue),
  and only confirming there sends the request, with the
  `until_timer_ends` lock. Nothing sent carries a time; the wall clock is
  read only to show when the session would end.

  An unavailable Start keeps its place in the tab order and says why
  (`aria-disabled` and `aria-describedby`) instead of being `disabled`.

  Select triggers: what a trigger shows goes inside `SelectValue`, even
  when it is our own markup. The list opens over its trigger with the
  chosen option in line with it (`position: "item-aligned"`, the default of
  `SelectContent`), and reka-ui places it from the `SelectValue` element:
  without one, the open list stays outside the window while the rest of
  the window ignores the mouse until Escape closes it.

  Under the idle Timer, today's totals (timer/TodayTotals.vue).
-->
<script setup lang="ts">
import { LockIcon, PlayIcon } from "@lucide/vue";
import { useIntervalFn, useNow } from "@vueuse/core";
import { computed, ref, useId, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";

import TimerRing from "@/components/TimerRing.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent } from "@/components/ui/card";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { useAppsToClose } from "@/composables/useAppsToClose";
import { useBlocklistChoice } from "@/composables/useBlocklistChoice";
import { useEngineState } from "@/composables/useEngineState";
import {
  usePresetChoice,
  type PresetOption,
} from "@/composables/usePresetChoice";
import { useStartSession } from "@/composables/useStartSession";
import { useTimeFormat } from "@/composables/useTimeFormat";
import { estimatedEnd, samePreset, sessionMinutes } from "@/lib/presets";
import type {
  LockKind,
  PomodoroPreset,
  StartSessionRequest,
} from "@/services/types";
import { useUiStore } from "@/stores/ui";

import ActiveSession from "./timer/ActiveSession.vue";
import CloseAppsDialog from "./timer/CloseAppsDialog.vue";
import StrictConfirmDialog from "./timer/StrictConfirmDialog.vue";
import TodayTotals from "./timer/TodayTotals.vue";

const { t } = useI18n();
const router = useRouter();
const ui = useUiStore();
const {
  data: engineState,
  status: engineStatus,
  dataUpdatedAt: engineUpdatedAt,
} = useEngineState();
const {
  options: presetOptions,
  selected: selectedPreset,
  ready: presetsReady,
  select: selectPreset,
} = usePresetChoice();
const {
  lists: blocklists,
  selected: selectedBlocklist,
  status: blocklistStatus,
  select: selectBlocklist,
} = useBlocklistChoice();
const { start, pending: starting, error: startErrorCode } = useStartSession();
const {
  names: appsToClose,
  asking: askingApps,
  ask: askAppsToClose,
  stop: stopAskingApps,
} = useAppsToClose();
const { formatDuration, formatTimeOfDay, shownHour } = useTimeFormat();

/** Ids that tie the labels and explanations to their controls. */
const ids = {
  blocklistLabel: useId(),
  blocklistHint: useId(),
  presetLabel: useId(),
  strictTitle: useId(),
  strictDescription: useId(),
};

/**
 * What the screen shows: the idle controls only once the service has said
 * no session runs. A state that couldn't be read (or read again) is
 * unknown, and offers no Start either.
 */
const view = computed<"checking" | "unavailable" | "running" | "idle">(() => {
  if (engineStatus.value === "pending") return "checking";
  if (engineStatus.value === "error" || engineState.value === undefined) {
    return "unavailable";
  }
  return engineState.value.phase === "idle" ? "idle" : "running";
});

const preset = computed<PomodoroPreset>(() => selectedPreset.value.preset);
const focusMs = computed(() => preset.value.focus_min * 60_000);

// The wall clock, for the estimated end only, read once a second (rather
// than on every animation frame, useNow's default): fine enough for a time
// shown to the minute.
const now = useNow({ scheduler: (tick) => useIntervalFn(tick, 1000) });
const endsAt = computed(() => estimatedEnd(now.value, preset.value));
const totalLength = computed(() =>
  formatDuration(sessionMinutes(preset.value)),
);
// The hour is the plural count, for Spanish "a la 1:05" but "a las 14:10".
const estimatedEndText = computed(() =>
  t(
    "timer.estimatedEnd",
    { time: formatTimeOfDay(endsAt.value), duration: totalLength.value },
    shownHour(endsAt.value),
  ),
);

/** A preset's name: a built-in one's, or "Your default". */
function presetName(option: PresetOption): string {
  if (option.builtIn === undefined) return t("presets.userDefault");
  const name = t(`presets.${option.builtIn}`);
  return option.isDefault ? t("presets.markedDefault", { name }) : name;
}

/** A preset's lengths, `25 / 5 / 15`. */
function presetDurations(value: PomodoroPreset): string {
  return t("presets.durations", {
    focus: value.focus_min,
    short: value.short_break_min,
    long: value.long_break_min,
  });
}

/** The color of a blocklist's swatch, if it is a `#rrggbb` color. */
function swatchStyle(color: string): Record<string, string> {
  return /^#[0-9a-f]{6}$/i.test(color) ? { backgroundColor: color } : {};
}

function onPresetChosen(value: unknown): void {
  if (typeof value === "string") selectPreset(value);
}

function onBlocklistChosen(value: unknown): void {
  if (typeof value === "string") selectBlocklist(value);
}

function openBlocklists(): void {
  void router.push({ name: "blocklists" });
}

/** Why the blocklist can't be used yet, if it can't. */
const blocklistHint = computed<string | null>(() => {
  switch (blocklistStatus.value) {
    case "loading":
      return t("timer.loadingBlocklists");
    case "error":
      return t("timer.blocklistsUnavailable");
    case "empty":
      return t("timer.noBlocklists");
    case "missing":
      return t("timer.chooseBlocklistToStart");
    default:
      return null;
  }
});

const canStart = computed(
  () =>
    view.value === "idle" &&
    presetsReady.value &&
    blocklistStatus.value === "ready" &&
    !askingApps.value &&
    !starting.value,
);

/** The explanation Start points at, when it is shown. */
const startDescribedBy = computed(() =>
  blocklistHint.value !== null ? ids.blocklistHint : undefined,
);

const startError = computed<string | null>(() => {
  if (startErrorCode.value === null) return null;
  return startErrorCode.value === "service_unavailable"
    ? t("timer.startErrors.serviceUnavailable")
    : t("timer.startErrors.other");
});

/** What a session is started with, but its lock. */
type SessionChoice = Omit<StartSessionRequest, "lock">;

/** The blocklist and preset chosen now, if a session can start with them. */
function currentChoice(): SessionChoice | null {
  const blocklist = selectedBlocklist.value;
  if (!canStart.value || blocklist === undefined) return null;
  const chosen = preset.value;
  return {
    blocklist_id: blocklist.id,
    // Exactly the four fields of a preset.
    preset: {
      focus_min: chosen.focus_min,
      short_break_min: chosen.short_break_min,
      long_break_min: chosen.long_break_min,
      cycles: chosen.cycles,
    },
  };
}

/** Sends `start_session` with `choice`, unless a session runs. */
async function startWith(choice: SessionChoice, lock: LockKind): Promise<void> {
  if (view.value === "idle") await start({ ...choice, lock });
}

/** The dialog that is open: the strict confirmation or the apps' warning. */
const openDialog = ref<"strict" | "apps" | null>(null);
/** Whether a start was tried since the dialog opened. */
const dialogTried = ref(false);
/** What the apps' warning is about, and starts once confirmed. */
const warnedChoice = ref<SessionChoice | null>(null);

function show(dialog: "strict" | "apps"): void {
  dialogTried.value = false;
  openDialog.value = dialog;
}

/** Follows a dialog that the user closes. */
function onDialogOpen(open: boolean): void {
  if (!open) openDialog.value = null;
}

// A session that starts some other way (the tray, say) closes the dialog,
// or drops the question about the open apps, so that nothing opens or
// starts when the session ends.
watch(view, (value) => {
  if (value === "idle") return;
  openDialog.value = null;
  stopAskingApps();
});

/** The start error, once a start from the open dialog failed. */
const dialogError = computed(() =>
  dialogTried.value ? startError.value : null,
);

/**
 * The start error the page shows: none while the open dialog shows it, so
 * that it is announced once (one `role="alert"`).
 */
const pageStartError = computed(() =>
  openDialog.value !== null && dialogError.value !== null
    ? null
    : startError.value,
);

/** Whether Start would still start `choice`, without strict mode. */
function isStillChosen(choice: SessionChoice): boolean {
  const now = currentChoice();
  return (
    now !== null &&
    now.blocklist_id === choice.blocklist_id &&
    samePreset(now.preset, choice.preset) &&
    !ui.strictRequested
  );
}

async function onStart(): Promise<void> {
  const choice = currentChoice();
  if (choice === null) return;
  if (ui.strictRequested) {
    show("strict");
    return;
  }
  const answered = await askAppsToClose(choice.blocklist_id);
  if (!answered || !isStillChosen(choice)) return;
  if (appsToClose.value.length > 0) {
    warnedChoice.value = choice;
    show("apps");
    return;
  }
  await startWith(choice, { kind: "none" });
}

/** Starts `choice` from the open dialog, and closes it if it started. */
async function startFromDialog(
  choice: SessionChoice | null,
  lock: LockKind,
): Promise<void> {
  if (choice === null || starting.value) return;
  dialogTried.value = true;
  await startWith(choice, lock);
  if (startErrorCode.value === null) openDialog.value = null;
}
</script>

<template>
  <div
    class="flex flex-col @container"
    :class="view === 'idle' ? 'gap-5' : 'gap-8'"
  >
    <header class="flex items-start justify-between gap-4">
      <div class="flex flex-col gap-0.5">
        <h1 class="font-heading text-2xl font-semibold">
          {{ t("screens.timer") }}
        </h1>
        <p v-if="view === 'idle'" class="text-muted-foreground">
          {{ t("timer.ready") }}
        </p>
      </div>
      <Badge v-if="view === 'idle'" variant="outline" class="h-7 px-3 text-sm">
        {{ t("timer.cycle", { current: 1, total: preset.cycles }) }}
      </Badge>
    </header>

    <p v-if="view === 'checking'" class="text-muted-foreground">
      {{ t("timer.checkingState") }}
    </p>
    <p v-else-if="view === 'unavailable'" class="text-muted-foreground">
      {{ t("timer.stateUnavailable") }}
    </p>
    <ActiveSession
      v-else-if="view === 'running' && engineState !== undefined"
      :state="engineState"
      :updated-at="engineUpdatedAt"
    />

    <!-- Two columns from 40rem of page width, so the ring's column keeps
         at least 16rem; the default window (960 px) has them, with room to
         spare if a scrollbar appears, and the narrowest one (780 px) stacks
         them. The choices' column is 21.5rem, wide enough for the strict
         mode text to take two lines in English, which, with the spacing
         below, keeps the whole idle page within the default window, as in
         the mockup. -->
    <div
      v-else
      class="grid items-center gap-8 @min-[40rem]:grid-cols-[1fr_minmax(0,21.5rem)]"
    >
      <div class="flex flex-col items-center gap-6">
        <TimerRing
          :remaining-ms="focusMs"
          :total-ms="focusMs"
          :phase-label="t('phases.focus')"
          idle
        />
        <ul class="bg-card flex gap-1 rounded-xl border p-1 text-sm">
          <li class="bg-primary/15 rounded-lg px-3 py-1.5 font-medium">
            {{ t("timer.summary.focus", { minutes: preset.focus_min }) }}
          </li>
          <li class="text-muted-foreground px-3 py-1.5">
            {{
              t("timer.summary.shortBreak", { minutes: preset.short_break_min })
            }}
          </li>
          <li class="text-muted-foreground px-3 py-1.5">
            {{
              t("timer.summary.longBreak", { minutes: preset.long_break_min })
            }}
          </li>
        </ul>
      </div>

      <Card>
        <CardContent class="flex flex-col gap-4">
          <div class="flex flex-col gap-1.5">
            <Label :id="ids.blocklistLabel" as="span">
              {{ t("timer.blocklist") }}
            </Label>
            <Select
              v-if="
                blocklistStatus === 'ready' || blocklistStatus === 'missing'
              "
              :model-value="ui.selectedBlocklistId ?? undefined"
              @update:model-value="onBlocklistChosen"
            >
              <SelectTrigger
                :aria-labelledby="ids.blocklistLabel"
                class="w-full data-[size=default]:h-9"
              >
                <!-- SelectValue is required: see "Select triggers" above. -->
                <SelectValue>
                  <span
                    v-if="selectedBlocklist"
                    class="flex min-w-0 items-center gap-2"
                  >
                    <span
                      class="bg-muted size-3 shrink-0 rounded-sm"
                      :style="swatchStyle(selectedBlocklist.color)"
                      aria-hidden="true"
                    />
                    <span class="truncate">{{ selectedBlocklist.name }}</span>
                  </span>
                  <span v-else class="text-muted-foreground">
                    {{ t("timer.chooseBlocklist") }}
                  </span>
                </SelectValue>
              </SelectTrigger>
              <SelectContent>
                <SelectItem
                  v-for="list in blocklists"
                  :key="list.id"
                  :value="list.id"
                >
                  <span
                    class="bg-muted size-3 shrink-0 rounded-sm"
                    :style="swatchStyle(list.color)"
                    aria-hidden="true"
                  />
                  {{ list.name }}
                </SelectItem>
              </SelectContent>
            </Select>
            <p
              v-if="blocklistHint !== null"
              :id="ids.blocklistHint"
              class="text-muted-foreground text-sm"
            >
              {{ blocklistHint }}
            </p>
            <Button
              v-if="blocklistStatus === 'empty'"
              variant="outline"
              class="self-start"
              @click="openBlocklists"
            >
              {{ t("timer.openBlocklists") }}
            </Button>
          </div>

          <div class="flex flex-col gap-1.5">
            <Label :id="ids.presetLabel" as="span">
              {{ t("timer.preset") }}
            </Label>
            <Select
              :model-value="selectedPreset.key"
              @update:model-value="onPresetChosen"
            >
              <SelectTrigger
                :aria-labelledby="ids.presetLabel"
                class="w-full data-[size=default]:h-9"
              >
                <!-- SelectValue is required: see "Select triggers" above. -->
                <SelectValue>
                  <span class="truncate">
                    <span class="font-medium">{{
                      presetName(selectedPreset)
                    }}</span>
                    <span class="text-muted-foreground">
                      · {{ presetDurations(selectedPreset.preset) }} ·
                      {{ t("presets.cycles", selectedPreset.preset.cycles) }}
                    </span>
                  </span>
                </SelectValue>
              </SelectTrigger>
              <SelectContent>
                <SelectItem
                  v-for="option in presetOptions"
                  :key="option.key"
                  :value="option.key"
                >
                  <span class="font-medium">{{ presetName(option) }}</span>
                  <span class="text-muted-foreground">
                    · {{ presetDurations(option.preset) }} ·
                    {{ t("presets.cycles", option.preset.cycles) }}
                  </span>
                </SelectItem>
              </SelectContent>
            </Select>
          </div>

          <div
            class="border-strict/40 bg-strict/10 flex items-start gap-3 rounded-lg border p-3"
          >
            <LockIcon
              class="text-strict mt-0.5 size-5 shrink-0"
              aria-hidden="true"
            />
            <div class="flex min-w-0 flex-1 flex-col gap-0.5">
              <p :id="ids.strictTitle" class="font-medium">
                {{ t("timer.strictTitle") }}
              </p>
              <p :id="ids.strictDescription" class="text-foreground/65">
                {{ t("timer.strictDescription") }}
              </p>
            </div>
            <Switch
              :model-value="ui.strictRequested"
              :aria-labelledby="ids.strictTitle"
              :aria-describedby="ids.strictDescription"
              class="data-checked:bg-strict mt-0.5"
              @update:model-value="ui.setStrictRequested"
            />
          </div>

          <div class="flex flex-col gap-2">
            <Button
              size="lg"
              class="h-10 w-full text-base aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
              :aria-disabled="canStart ? undefined : 'true'"
              :aria-describedby="startDescribedBy"
              @click="onStart"
            >
              <PlayIcon class="fill-current" aria-hidden="true" />
              {{ t("timer.start") }}
            </Button>
            <p
              v-if="pageStartError !== null"
              role="alert"
              class="text-destructive text-sm"
            >
              {{ pageStartError }}
            </p>
            <p class="text-muted-foreground text-center text-sm">
              {{ estimatedEndText }}
            </p>
          </div>
        </CardContent>
      </Card>

      <StrictConfirmDialog
        v-if="selectedBlocklist !== undefined"
        :open="openDialog === 'strict'"
        :blocklist="selectedBlocklist"
        :preset="preset"
        :ends-at="endsAt"
        :pending="starting"
        :error="dialogError"
        @update:open="onDialogOpen"
        @confirm="
          startFromDialog(currentChoice(), { kind: 'until_timer_ends' })
        "
      />
      <CloseAppsDialog
        :open="openDialog === 'apps'"
        :names="appsToClose"
        :pending="starting"
        :error="dialogError"
        @update:open="onDialogOpen"
        @confirm="startFromDialog(warnedChoice, { kind: 'none' })"
      />
    </div>

    <TodayTotals v-if="view === 'idle'" />
  </div>
</template>
