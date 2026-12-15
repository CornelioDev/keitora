<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  Asks for a blocklist's name: for a new list, or to rename one. The name
  is checked as the service checks it (not blank, at most 256 bytes, no
  control character), with VeeValidate and a Zod schema, and only a valid,
  trimmed name is emitted with `submit`. The page sends the request and
  closes the dialog once it succeeded; while it is on its way the button
  can't be pressed again, and if it failed, `error` says why.

  Every opening starts from `initialName` with no message.
-->
<script setup lang="ts">
import { useForm } from "vee-validate";
import { watch } from "vue";
import { useI18n } from "vue-i18n";
import { z } from "zod";

import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from "@/components/ui/form";
import { Input } from "@/components/ui/input";
import { MAX_NAME_BYTES, utf8Length } from "@/lib/blocklist";
import { toTypedSchema } from "@/lib/zodTypedSchema";

const props = defineProps<{
  /** The dialog's title. */
  title: string;
  /** What the dialog is for, under the title. */
  description: string;
  /** The confirm button's text. */
  confirmLabel: string;
  /** The name the field starts with. */
  initialName: string;
  /** Whether the request is on its way. */
  pending: boolean;
  /** Why the last request failed, already translated. */
  error: string | null;
}>();

const emit = defineEmits<{
  /** The user confirmed a valid name, trimmed. */
  submit: [name: string];
}>();

/** Whether the dialog is open. */
const open = defineModel<boolean>("open", { required: true });

const { t } = useI18n();

/** Category Cc: the control characters the service refuses in a name. */
const CONTROL = /\p{Cc}/u;

// Messages are looked up when the name is checked, so they follow the
// app's language.
const { handleSubmit, resetForm } = useForm({
  validationSchema: toTypedSchema(
    z.object({
      name: z
        .string()
        .trim()
        .superRefine((value, ctx) => {
          let problem: string | null = null;
          if (value === "") problem = "empty";
          else if (utf8Length(value) > MAX_NAME_BYTES) problem = "tooLong";
          else if (CONTROL.test(value)) problem = "invalid";
          if (problem !== null) {
            ctx.addIssue({
              code: "custom",
              message: t(`blocklists.nameErrors.${problem}`),
            });
          }
        }),
    }),
  ),
  initialValues: { name: props.initialName },
});

watch(
  open,
  (isOpen) => {
    if (isOpen) resetForm({ values: { name: props.initialName } });
  },
  { immediate: true },
);

const onSubmit = handleSubmit(({ name }) => {
  if (!props.pending) emit("submit", name);
});
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent :show-close-button="false">
      <form class="grid gap-4" novalidate @submit="onSubmit">
        <DialogHeader>
          <DialogTitle class="text-lg font-semibold">{{ title }}</DialogTitle>
          <DialogDescription>{{ description }}</DialogDescription>
        </DialogHeader>

        <FormField v-slot="{ componentField }" name="name">
          <FormItem>
            <FormLabel>{{ t("blocklists.nameDialog.label") }}</FormLabel>
            <FormControl>
              <Input v-bind="componentField" class="h-10" autocomplete="off" />
            </FormControl>
            <FormMessage />
          </FormItem>
        </FormField>

        <p v-if="error !== null" role="alert" class="text-destructive text-sm">
          {{ error }}
        </p>

        <DialogFooter>
          <DialogClose as-child>
            <Button type="button" variant="outline">
              {{ t("blocklists.nameDialog.cancel") }}
            </Button>
          </DialogClose>
          <Button
            type="submit"
            class="aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
            :aria-disabled="pending ? 'true' : undefined"
          >
            {{ confirmLabel }}
          </Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
