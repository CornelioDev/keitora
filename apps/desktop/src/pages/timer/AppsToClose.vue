<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The names of the open apps a session would close, in the two dialogs that
  warn about them (CloseAppsDialog.vue and StrictConfirmDialog.vue). A long
  list scrolls, so the dialog's buttons stay in the window; the webview lets
  the keyboard reach a list that scrolls.
-->
<script setup lang="ts">
defineProps<{
  /** The apps' names, in the service's order, each once. */
  names: readonly string[];
}>();
</script>

<template>
  <ul class="max-h-40 overflow-y-auto rounded-lg border px-4 py-2">
    <li v-for="name in names" :key="name" class="py-1 font-medium break-words">
      {{ name }}
    </li>
  </ul>
</template>
