<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  One app in the Add application dialog: an option of its `Command` list,
  with a letter avatar, the app's name and its executable (its full path as
  a tooltip), and a check box drawn for the eye. The option itself is what
  is ticked (`aria-selected`), so the box is a plain element styled like
  the shadcn-vue `Checkbox`, hidden from assistive technology: a real
  checkbox, even out of the tab order, would be a control nested in the
  option (axe `nested-interactive`). An app the list already has
  is disabled and says so. Names and paths are user-controlled, so they are
  only ever shown as text.
-->
<script setup lang="ts">
import { CheckIcon } from "@lucide/vue";
import { useI18n } from "vue-i18n";

import { CommandItem } from "@/components/ui/command";
import { avatarLetter } from "@/lib/apps";

defineProps<{
  /** The option's value: the app's path, ignoring case. */
  value: string;
  /** The app's name. */
  name: string;
  /** Its file name, such as `steam.exe`. */
  exe: string;
  /** Its full path. */
  path: string;
  /** Whether it is ticked. */
  ticked: boolean;
  /** Whether the list already has it: ticked, and can't be chosen. */
  already: boolean;
}>();

const { t } = useI18n();

/** The avatar's background: one of a few tints, always the same for a name. */
const TINTS = ["bg-primary/20", "bg-break/20", "bg-strict/20", "bg-muted"];
function tintOf(name: string): string {
  let sum = 0;
  for (const char of name) sum = (sum + (char.codePointAt(0) ?? 0)) % 997;
  return TINTS[sum % TINTS.length] ?? "bg-muted";
}
</script>

<template>
  <!-- The item's own check mark (its last child) is replaced by the checkbox. -->
  <CommandItem
    :value="value"
    :disabled="already"
    class="gap-3 py-2 [&>svg:last-child]:hidden"
  >
    <span
      aria-hidden="true"
      class="text-foreground flex size-9 shrink-0 items-center justify-center rounded-md text-sm font-semibold"
      :class="tintOf(name)"
      >{{ avatarLetter(name, exe) }}</span
    >
    <span class="flex min-w-0 flex-1 flex-col">
      <span class="truncate font-medium">{{ name }}</span>
      <span
        class="text-muted-foreground truncate font-mono text-xs"
        :title="path"
        >{{ exe }}</span
      >
    </span>
    <span v-if="already" class="text-muted-foreground shrink-0 text-xs">
      {{ t("blocklists.addApp.already") }}
    </span>
    <span
      aria-hidden="true"
      data-slot="checkbox"
      class="flex size-4 shrink-0 items-center justify-center rounded-[4px] border"
      :class="[
        ticked
          ? 'bg-primary text-primary-foreground border-primary'
          : 'border-input dark:bg-input/30',
        { 'opacity-50': already },
      ]"
    >
      <CheckIcon v-if="ticked" class="size-3.5" />
    </span>
  </CommandItem>
</template>
