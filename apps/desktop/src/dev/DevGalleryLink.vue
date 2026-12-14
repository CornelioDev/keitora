<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  A link from the sidebar to the component gallery, the development-only
  route of src/router/index.ts, since the window has no address bar to open
  it with. AppSidebar.vue loads it behind `import.meta.env.DEV`, so
  production builds leave it out; because it never reaches users, its text
  is not translated.
-->
<script setup lang="ts">
import { BlocksIcon } from "@lucide/vue";
import { RouterLink, useRoute } from "vue-router";

import {
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
} from "@/components/ui/sidebar";

const route = useRoute();
</script>

<template>
  <SidebarMenu>
    <SidebarMenuItem>
      <SidebarMenuButton as-child :is-active="route.name === 'dev-gallery'">
        <RouterLink :to="{ name: 'dev-gallery' }">
          <BlocksIcon aria-hidden="true" />
          <span>Component gallery (dev)</span>
        </RouterLink>
      </SidebarMenuButton>
    </SidebarMenuItem>
  </SidebarMenu>
</template>
