<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The field and Add button above a list of site patterns: the sites a list
  blocks, or its exceptions (mockup docs/assets/mockups/04-blocklists-
  sites.png). VeeValidate with a Zod schema (docs/ui-stack.md, "Forms")
  checks the pattern as T-1.4's matcher would (lib/sitePattern.ts) and
  refuses one the list already has, with the message under the field; only
  a valid pattern reaches `submit`. The service checks it again, and the
  page shows its answer.

  While `locked`, the field is read-only and Add is unavailable
  (`aria-disabled`, pointing at the page's explanation): nothing is checked
  or sent.
-->
<script setup lang="ts">
import { useForm } from "vee-validate";
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { z } from "zod";

import { Button } from "@/components/ui/button";
import {
  FormControl,
  FormField,
  FormItem,
  FormLabel,
  FormMessage,
} from "@/components/ui/form";
import { Input } from "@/components/ui/input";
import { patternProblem, samePattern } from "@/lib/sitePattern";
import { toTypedSchema } from "@/lib/zodTypedSchema";

const props = defineProps<{
  /** The field's label, for screen readers (the placeholder shows). */
  label: string;
  /** Examples of what to type. */
  placeholder: string;
  /** The Add button's text. */
  addLabel: string;
  /** The patterns the list already has. */
  taken: readonly string[];
  /**
   * Sends the trimmed pattern; resolves to whether it was added, which
   * clears the field.
   */
  submit: (pattern: string) => Promise<boolean>;
  /** Whether adding is unavailable now. */
  locked?: boolean;
  /** The id of the text that says why, while locked. */
  lockedHint?: string;
}>();

const { t } = useI18n();

// Messages are looked up when the pattern is checked, so they follow the
// app's language.
const schema = computed(() =>
  toTypedSchema(
    z.object({
      pattern: z.string().superRefine((value, ctx) => {
        const problem =
          patternProblem(value) ??
          (props.taken.some((taken) => samePattern(taken, value))
            ? "duplicate"
            : null);
        if (problem !== null) {
          ctx.addIssue({
            code: "custom",
            message: t(`blocklists.patternErrors.${problem}`),
          });
        }
      }),
    }),
  ),
);

const { handleSubmit, resetForm, isSubmitting } = useForm({
  validationSchema: schema,
  initialValues: { pattern: "" },
});

const send = handleSubmit(async ({ pattern }) => {
  if (await props.submit(pattern.trim())) resetForm();
});

function onSubmit(event: Event): void {
  event.preventDefault();
  if (props.locked || isSubmitting.value) return;
  void send(event);
}
</script>

<template>
  <form class="flex items-start gap-2" novalidate @submit="onSubmit">
    <FormField v-slot="{ componentField }" name="pattern">
      <FormItem class="min-w-0 flex-1">
        <FormLabel class="sr-only">{{ label }}</FormLabel>
        <FormControl>
          <Input
            v-bind="componentField"
            class="h-10 font-mono"
            :placeholder="placeholder"
            :readonly="locked"
            autocomplete="off"
            spellcheck="false"
          />
        </FormControl>
        <FormMessage />
      </FormItem>
    </FormField>
    <Button
      type="submit"
      class="h-10 px-4 aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
      :aria-disabled="locked || isSubmitting ? 'true' : undefined"
      :aria-describedby="locked ? lockedHint : undefined"
    >
      {{ addLabel }}
    </Button>
  </form>
</template>
