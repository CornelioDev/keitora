<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The confirmation before a blocklist is deleted, which can't be undone.
  Confirming only emits `confirm`: the page sends the request and closes
  the dialog once it succeeded. Cancel and Escape close it.
-->
<script setup lang="ts">
import { useI18n } from "vue-i18n";

import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";

const props = defineProps<{
  /** The name of the list to delete. */
  name: string;
  /** Whether the request is on its way. */
  pending: boolean;
  /** Why the last request failed, already translated. */
  error: string | null;
}>();

const emit = defineEmits<{
  /** The user confirmed the deletion. */
  confirm: [];
}>();

/** Whether the dialog is open. */
const open = defineModel<boolean>("open", { required: true });

const { t } = useI18n();

function onConfirm(): void {
  if (!props.pending) emit("confirm");
}
</script>

<template>
  <AlertDialog v-model:open="open">
    <AlertDialogContent>
      <AlertDialogHeader>
        <AlertDialogTitle class="text-lg font-semibold">
          {{ t("blocklists.deleteDialog.title", { name }) }}
        </AlertDialogTitle>
        <AlertDialogDescription>
          {{ t("blocklists.deleteDialog.description") }}
        </AlertDialogDescription>
      </AlertDialogHeader>

      <p v-if="error !== null" role="alert" class="text-destructive text-sm">
        {{ error }}
      </p>

      <AlertDialogFooter>
        <AlertDialogCancel>
          {{ t("blocklists.deleteDialog.cancel") }}
        </AlertDialogCancel>
        <Button
          variant="destructive"
          class="aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
          :aria-disabled="pending ? 'true' : undefined"
          @click="onConfirm"
        >
          {{ t("blocklists.deleteDialog.confirm") }}
        </Button>
      </AlertDialogFooter>
    </AlertDialogContent>
  </AlertDialog>
</template>
