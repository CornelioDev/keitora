<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  One row of a blocklist (docs/ui-stack.md, "Custom components"; mockups
  docs/assets/mockups/04-blocklists-*.png): an icon, the pattern or the
  application's name, an optional second line (the executable), an
  optional kind badge, and a remove button named after the row's item.

  It only shows and asks: pressing remove emits `remove`, and the page
  decides. While `locked`, the button stays in the tab order but is
  unavailable (`aria-disabled`), points at the page's explanation, and
  emits nothing.
-->
<script setup lang="ts">
import { Trash2Icon } from "@lucide/vue";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";

const props = defineProps<{
  /** The pattern or name the row is about. */
  label: string;
  /** Whether the label is a site pattern, shown in the monospace font. */
  mono?: boolean;
  /** A second line under the label, such as an executable. */
  detail?: string | null;
  /** A short badge after the label, such as the site's kind. */
  badge?: string | null;
  /** The remove button's accessible name, which names the item. */
  removeLabel: string;
  /** Whether removing is unavailable now. */
  locked?: boolean;
  /** The id of the text that says why, while locked. */
  lockedHint?: string;
}>();

const emit = defineEmits<{
  /** The user asked to remove the item. */
  remove: [];
}>();

function onRemove(): void {
  if (!props.locked) emit("remove");
}
</script>

<template>
  <li class="flex min-h-12 items-center gap-3 border-b py-2 last:border-b-0">
    <span
      class="text-muted-foreground flex size-8 shrink-0 items-center justify-center"
    >
      <slot name="icon" />
    </span>
    <span class="flex min-w-0 flex-1 flex-col">
      <span class="truncate" :class="mono ? 'font-mono' : 'font-medium'">
        {{ label }}
      </span>
      <span
        v-if="detail"
        class="text-muted-foreground truncate font-mono text-sm"
      >
        {{ detail }}
      </span>
    </span>
    <Badge v-if="badge" variant="secondary" class="shrink-0">
      {{ badge }}
    </Badge>
    <Button
      variant="ghost"
      size="icon"
      class="shrink-0 aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
      :aria-label="removeLabel"
      :aria-disabled="locked ? 'true' : undefined"
      :aria-describedby="locked ? lockedHint : undefined"
      @click="onRemove"
    >
      <Trash2Icon aria-hidden="true" />
    </Button>
  </li>
</template>
