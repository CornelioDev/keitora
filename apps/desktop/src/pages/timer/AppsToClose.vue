<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The names of the open apps a session would close, in the two dialogs that
  warn about them (CloseAppsDialog.vue and StrictConfirmDialog.vue). It never
  scrolls on its own: the part of the dialog it is in does.
-->
<script setup lang="ts">
defineProps<{
  /** The apps' names, in the service's order, each once. */
  names: readonly string[];
}>();
</script>

<template>
  <ul class="rounded-lg border px-4 py-2">
    <li v-for="name in names" :key="name" class="py-1 font-medium break-words">
      {{ name }}
    </li>
  </ul>
</template>
