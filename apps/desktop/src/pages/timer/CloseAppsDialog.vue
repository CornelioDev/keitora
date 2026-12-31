<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The warning before a session without strict mode closes open apps
  (T-6.18, ADR-0042), part of the Timer page, which opens it from Start
  when the service names any. With strict mode on, StrictConfirmDialog.vue
  shows the same names instead.

  It is a notice, not a rule: the service closes the apps whether or not
  this was shown. Confirming only emits `confirm`: the page sends the
  request, and closes the dialog once it succeeded. Cancel, which has the
  focus when it opens, and Escape close it; a click outside does nothing
  (the defaults of an alert dialog).

  The dialog never outgrows the window: a list that doesn't fit scrolls
  between the title and the buttons.
-->
<script setup lang="ts">
import { TriangleAlertIcon } from "@lucide/vue";
import { useId, useTemplateRef } from "vue";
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
import { useScrollTabStop } from "@/composables/useScrollTabStop";

import AppsToClose from "./AppsToClose.vue";

const props = defineProps<{
  /** The names of the open apps the session would close. */
  names: readonly string[];
  /** Whether a start request is on its way. */
  pending: boolean;
  /** Why the last start from this dialog failed, already translated. */
  error: string | null;
}>();

const emit = defineEmits<{
  /** The user asked to start the session and close the apps. */
  confirm: [];
}>();

/** Whether the dialog is open. */
const open = defineModel<boolean>("open", { required: true });

const { t } = useI18n();

const ids = { title: useId() };
const scrollTabStop = useScrollTabStop(useTemplateRef("scroller"));

function onConfirm(): void {
  if (!props.pending) emit("confirm");
}
</script>

<template>
  <AlertDialog v-model:open="open">
    <AlertDialogContent
      class="flex max-h-[calc(100dvh-2rem)] flex-col sm:max-w-md"
    >
      <AlertDialogHeader>
        <AlertDialogMedia>
          <TriangleAlertIcon aria-hidden="true" />
        </AlertDialogMedia>
        <AlertDialogTitle class="text-lg font-semibold">
          <span :id="ids.title">{{ t("timer.closeApps.title") }}</span>
        </AlertDialogTitle>
        <AlertDialogDescription class="text-pretty">
          {{ t("timer.closeApps.description") }}
        </AlertDialogDescription>
      </AlertDialogHeader>

      <div
        ref="scroller"
        role="group"
        :aria-labelledby="ids.title"
        :tabindex="scrollTabStop"
        class="-mx-4 overflow-y-auto px-4 focus-visible:outline-2 focus-visible:outline-ring focus-visible:-outline-offset-2"
      >
        <AppsToClose :names="names" />
      </div>

      <p v-if="error !== null" role="alert" class="text-destructive text-sm">
        {{ error }}
      </p>

      <AlertDialogFooter>
        <AlertDialogCancel>{{ t("timer.closeApps.cancel") }}</AlertDialogCancel>
        <Button
          class="aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
          :aria-disabled="pending ? 'true' : undefined"
          @click="onConfirm"
        >
          {{ t("timer.closeApps.confirm") }}
        </Button>
      </AlertDialogFooter>
    </AlertDialogContent>
  </AlertDialog>
</template>
