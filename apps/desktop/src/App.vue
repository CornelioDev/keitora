<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  Root component: the app shell (src/components/layout/AppShell.vue), with
  the title bar, the sidebar and the screen the router shows. Development
  and production builds render the same shell; development builds only add
  a route to the component gallery (src/router/index.ts). It also gives the
  tray icon its texts in the app's language (useTray), and the
  notifications theirs, with the sound choice (useNotifications).
-->
<script setup lang="ts">
import AppShell from "./components/layout/AppShell.vue";
import { useNotifications } from "./composables/useNotifications";
import { useTray } from "./composables/useTray";

useTray();
useNotifications();
</script>

<template>
  <AppShell />
</template>
