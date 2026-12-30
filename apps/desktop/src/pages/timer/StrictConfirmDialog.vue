<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The confirmation before a strict session starts (docs/ui-stack.md, "MVP
  screens", 2; mockup docs/assets/mockups/02-strict-confirmation.png), part
  of the Timer page, which opens it from Start while strict mode is on.

  It says what can't be undone (stop, pause, editing the chosen blocklist,
  and that closing the app or restarting the PC doesn't end the session)
  and sums the session up: when it would end, how long it lasts and how
  many sites and apps the blocklist has. The end is an estimate (issue
  #198): the service counts only time the PC is awake, so it is worded as
  one and never sent anywhere. The counts come from `get_blocklist`; while
  they load, or if they can't be read, they are left out and the dialog
  works the same.

  Each time it opens, it asks which open apps the session would close, and
  names them if there are any, saying that they close without saving
  (T-6.18, ADR-0042). It never waits for that answer: until it comes, or if
  it can't be read, there is no notice and the dialog works the same.

  The confirm action stays unavailable until the acknowledgment is checked,
  and until then points at it (`aria-describedby`) to say why. It is never
  checked when the dialog opens, nor after the blocklist (or its
  name) or the preset it sums up changes while open. Confirming only emits `confirm`:
  the page sends the request, and closes the dialog once it succeeded.
  Cancel and Escape close it; a click outside does nothing (the default of
  an alert dialog).

  The dialog never outgrows the window: the summary and the open apps
  scroll if they don't fit, and the title, the acknowledgment and the
  buttons always stay in view.
-->
<script setup lang="ts">
import { LockIcon } from "@lucide/vue";
import { computed, ref, useId, useTemplateRef, watch } from "vue";
import { useI18n } from "vue-i18n";

import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogMedia,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Label } from "@/components/ui/label";
import { useAppsToClose } from "@/composables/useAppsToClose";
import { useScrollTabStop } from "@/composables/useScrollTabStop";
import { useSessionBlocklist } from "@/composables/useSessionBlocks";
import { useTimeFormat } from "@/composables/useTimeFormat";
import { sessionMinutes } from "@/lib/presets";
import type { BlocklistSummary, PomodoroPreset } from "@/services/types";

import AppsToClose from "./AppsToClose.vue";

const props = defineProps<{
  /** The blocklist the session would use. */
  blocklist: BlocklistSummary;
  /** The preset the session would run. */
  preset: PomodoroPreset;
  /** When the session would end if it started now (display only). */
  endsAt: Date;
  /** Whether a start request is on its way. */
  pending: boolean;
  /** Why the last start from this dialog failed, already translated. */
  error: string | null;
}>();

const emit = defineEmits<{
  /** The user acknowledged and asked to start the strict session. */
  confirm: [];
}>();

/** Whether the dialog is open. */
const open = defineModel<boolean>("open", { required: true });

const { t } = useI18n();
const { formatDuration, formatTimeOfDay, shownHour } = useTimeFormat();

const ids = {
  title: useId(),
  acknowledge: useId(),
  acknowledgeLabel: useId(),
};
const scrollTabStop = useScrollTabStop(useTemplateRef("scroller"));
const acknowledged = ref(false);

// Every opening asks for the acknowledgment again, and so does any change
// to what it acknowledges while the dialog is open: another blocklist, a
// renamed one, or another preset.
watch(open, (isOpen) => {
  if (isOpen) acknowledged.value = false;
});
watch(
  [
    () => props.blocklist.id,
    () => props.blocklist.name,
    () => props.preset.focus_min,
    () => props.preset.short_break_min,
    () => props.preset.long_break_min,
    () => props.preset.cycles,
  ],
  () => {
    acknowledged.value = false;
  },
);

// Read only while the dialog is open.
const details = useSessionBlocklist(
  computed(() => (open.value ? props.blocklist.id : null)),
);

// Asked once per opening, and again only for another blocklist.
const { names: appsToClose, ask: askAppsToClose } = useAppsToClose();
watch(
  () => (open.value ? props.blocklist.id : null),
  (id) => {
    if (id !== null) void askAppsToClose(id);
  },
  { immediate: true },
);

/** "7 sites · 3 apps", or `null` while the targets are unknown. */
const blocks = computed<string | null>(() => {
  const targets = details.data.value?.targets;
  if (targets === undefined) return null;
  const sites = targets.filter((target) => target.kind === "site").length;
  const apps = targets.filter((target) => target.kind === "app").length;
  return t("timer.strictConfirm.blocks", {
    sites: t("timer.strictConfirm.sites", sites),
    apps: t("timer.strictConfirm.apps", apps),
  });
});

const lockedText = computed(() =>
  t(
    "timer.strictConfirm.locked",
    { n: props.preset.cycles, blocklist: props.blocklist.name },
    props.preset.cycles,
  ),
);

const endText = computed(() =>
  t(
    "timer.strictConfirm.endsAt",
    { time: formatTimeOfDay(props.endsAt) },
    shownHour(props.endsAt),
  ),
);

const lengthText = computed(() => formatDuration(sessionMinutes(props.preset)));

const canConfirm = computed(() => acknowledged.value && !props.pending);

function onConfirm(): void {
  if (canConfirm.value) emit("confirm");
}
</script>

<template>
  <AlertDialog v-model:open="open">
    <AlertDialogContent
      class="flex max-h-[calc(100dvh-2rem)] flex-col sm:max-w-lg"
    >
      <AlertDialogHeader>
        <AlertDialogMedia class="bg-strict/15 ring-strict/40 ring-1">
          <LockIcon class="text-strict" aria-hidden="true" />
        </AlertDialogMedia>
        <AlertDialogTitle class="text-lg font-semibold">
          <span :id="ids.title">{{ t("timer.strictConfirm.title") }}</span>
        </AlertDialogTitle>
        <AlertDialogDescription class="text-pretty">
          {{ lockedText }}
          {{ t("timer.strictConfirm.persists") }}
        </AlertDialogDescription>
      </AlertDialogHeader>

      <div
        ref="scroller"
        role="group"
        :aria-labelledby="ids.title"
        :tabindex="scrollTabStop"
        class="-mx-4 flex flex-col gap-2 overflow-y-auto px-4 focus-visible:outline-2 focus-visible:outline-ring focus-visible:-outline-offset-2"
      >
        <dl class="grid grid-cols-2 gap-4 rounded-lg border p-4">
          <div class="flex flex-col gap-0.5">
            <dt class="text-muted-foreground text-sm">
              {{ t("timer.strictConfirm.endsLabel") }}
            </dt>
            <dd class="font-semibold">{{ endText }}</dd>
          </div>
          <div class="flex flex-col gap-0.5">
            <dt class="text-muted-foreground text-sm">
              {{ t("timer.strictConfirm.lengthLabel") }}
            </dt>
            <dd class="font-semibold">{{ lengthText }}</dd>
          </div>
          <div v-if="blocks !== null" class="flex flex-col gap-0.5">
            <dt class="text-muted-foreground text-sm">
              {{ t("timer.strictConfirm.blocksLabel") }}
            </dt>
            <dd class="font-semibold">{{ blocks }}</dd>
          </div>
        </dl>
        <p class="text-muted-foreground text-xs">
          {{ t("timer.strictConfirm.sleepNote") }}
        </p>
        <!-- Announced, as it can appear after the dialog opened. -->
        <div aria-live="polite">
          <div v-if="appsToClose.length > 0" class="flex flex-col gap-2 pt-2">
            <p class="text-sm">{{ t("timer.strictConfirm.openApps") }}</p>
            <AppsToClose :names="appsToClose" />
          </div>
        </div>
      </div>

      <div class="flex items-center gap-3">
        <Checkbox
          :id="ids.acknowledge"
          v-model="acknowledged"
          class="data-checked:bg-strict data-checked:border-strict data-checked:text-strict-foreground dark:data-checked:bg-strict"
        />
        <Label
          :id="ids.acknowledgeLabel"
          :for="ids.acknowledge"
          class="font-normal"
        >
          {{ t("timer.strictConfirm.acknowledge") }}
        </Label>
      </div>

      <p v-if="error !== null" role="alert" class="text-destructive text-sm">
        {{ error }}
      </p>

      <AlertDialogFooter>
        <AlertDialogCancel>
          {{ t("timer.strictConfirm.cancel") }}
        </AlertDialogCancel>
        <Button
          class="bg-strict text-strict-foreground hover:bg-strict/90 aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
          :aria-disabled="canConfirm ? undefined : 'true'"
          :aria-describedby="acknowledged ? undefined : ids.acknowledgeLabel"
          @click="onConfirm"
        >
          <LockIcon aria-hidden="true" />
          {{ t("timer.strictConfirm.confirm") }}
        </Button>
      </AlertDialogFooter>
    </AlertDialogContent>
  </AlertDialog>
</template>
