<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  Root component: the app shell (src/components/layout/AppShell.vue), with
  the title bar, the sidebar and the screen the router shows. Development
  and production builds render the same shell; development builds only add
  a route to the component gallery (src/router/index.ts).
-->
<script setup lang="ts">
import AppShell from "./components/layout/AppShell.vue";
</script>

<template>
  <AppShell />
</template>
