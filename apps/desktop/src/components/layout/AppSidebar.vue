<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The app's sidebar: the logo, the product name and a link to each of the four
  screens, in the order of the roadmap. It is the shadcn-vue `sidebar`
  component installed in T-0.8, in its fixed form (`collapsible="none"`,
  docs/ui-stack.md: "Fixed 220 px sidebar"), so it has no control to hide it
  and stays on every screen.

  vue-router marks the open screen's link with `aria-current="page"`, which
  a screen reader announces, and `isActive` gives it the highlight of the
  mockups (docs/assets/mockups).

  At the bottom, the blocking service's status (docs/ui-stack.md,
  "Window"), in a live region so that a screen reader announces a change,
  and under it, in a live region too, one line that sums up the extension in
  every browser (T-6.14). Only a browser whose extension can't reach every
  site gets a row of its own; the Settings page lists them all.
-->
<script setup lang="ts">
import {
  ChartColumnIcon,
  ListIcon,
  SlidersHorizontalIcon,
  TimerIcon,
} from "@lucide/vue";
import { computed, defineAsyncComponent } from "vue";
import { useI18n } from "vue-i18n";
import { RouterLink, useRoute } from "vue-router";

import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarHeader,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
} from "@/components/ui/sidebar";
import {
  countActiveBrowsers,
  EXTENSION_STATUS_KEY,
  useExtensionStatus,
} from "@/composables/useExtensionStatus";
import {
  SERVICE_STATUS_DOT,
  useServiceStatus,
} from "@/composables/useServiceStatus";

// The app's Content Security Policy blocks `data:` images, which Vite turns
// files this small into unless told not to.
import logo from "../../../../../docs/assets/brand/keitora-icon.svg?no-inline";
import logoSmall from "../../../../../docs/assets/brand/keitora-icon-small.svg?no-inline";

const { t } = useI18n();
const route = useRoute();
const serviceStatus = useServiceStatus();
const extensionRows = useExtensionStatus();
const activeBrowsers = computed(() => countActiveBrowsers(extensionRows.value));
const rowsWithoutAccess = computed(() =>
  extensionRows.value.filter((row) => row.status === "no_site_access"),
);

// Development builds add a link to the component gallery at the bottom.
// Production builds replace `import.meta.env.DEV` with `false` and drop the
// link and its import as dead code.
const devGalleryLink = import.meta.env.DEV
  ? defineAsyncComponent(() => import("@/dev/DevGalleryLink.vue"))
  : undefined;

/** The screens of the MVP, in the order they are listed in the roadmap. */
const items = computed(() => [
  { name: "timer", label: t("screens.timer"), icon: TimerIcon },
  { name: "blocklists", label: t("screens.blocklists"), icon: ListIcon },
  { name: "history", label: t("screens.history"), icon: ChartColumnIcon },
  {
    name: "settings",
    label: t("screens.settings"),
    icon: SlidersHorizontalIcon,
  },
]);
</script>

<template>
  <Sidebar collapsible="none" class="border-sidebar-border h-full border-r">
    <SidebarHeader>
      <div class="flex items-center gap-2 px-2 py-3">
        <!-- 32 px, which a scaled display draws with more pixels: each
             gets the drawing for its size (docs/ui-stack.md, "App icon"). -->
        <img
          :src="logoSmall"
          :srcset="`${logoSmall} 1x, ${logo} 1.5x`"
          alt=""
          class="size-8"
        />
        <span class="font-heading text-base font-semibold">
          {{ t("app.name") }}
        </span>
      </div>
    </SidebarHeader>
    <SidebarContent>
      <nav :aria-label="t('nav.label')">
        <SidebarGroup>
          <SidebarGroupContent>
            <SidebarMenu class="gap-1">
              <SidebarMenuItem v-for="item in items" :key="item.name">
                <SidebarMenuButton
                  as-child
                  size="lg"
                  :is-active="route.name === item.name"
                >
                  <RouterLink :to="{ name: item.name }">
                    <component :is="item.icon" aria-hidden="true" />
                    <span>{{ item.label }}</span>
                  </RouterLink>
                </SidebarMenuButton>
              </SidebarMenuItem>
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>
      </nav>
    </SidebarContent>
    <SidebarFooter>
      <p
        role="status"
        class="text-foreground/65 flex items-center gap-2 px-2 py-1 text-sm"
      >
        <span
          class="size-2 shrink-0 rounded-full"
          :class="SERVICE_STATUS_DOT[serviceStatus]"
          aria-hidden="true"
        />
        <span>{{ t(`sidebar.service.${serviceStatus}`) }}</span>
      </p>
      <div
        aria-live="polite"
        class="text-foreground/65 flex flex-col gap-1 text-sm"
      >
        <p class="flex items-center gap-2 px-2 py-1">
          <!-- Not an error with none active: a closed browser counts too. -->
          <span
            class="size-2 shrink-0 rounded-full"
            :class="activeBrowsers ? 'bg-break' : 'bg-muted-foreground'"
            aria-hidden="true"
          />
          <span>
            {{
              activeBrowsers === undefined
                ? t("sidebar.extension.unknown")
                : t("sidebar.extension.active", activeBrowsers)
            }}
          </span>
        </p>
        <ul v-if="rowsWithoutAccess.length > 0" class="flex flex-col gap-1">
          <li
            v-for="row in rowsWithoutAccess"
            :key="row.browser"
            class="flex items-center gap-2 px-2 py-1"
          >
            <span
              class="bg-strict size-2 shrink-0 rounded-full"
              aria-hidden="true"
            />
            <span>
              {{
                t("sidebar.extension.row", {
                  browser: t(`extension.shortBrowsers.${row.browser}`),
                  status: t(
                    `extension.status.${EXTENSION_STATUS_KEY[row.status]}`,
                  ),
                })
              }}
            </span>
          </li>
        </ul>
      </div>
      <component :is="devGalleryLink" v-if="devGalleryLink" />
    </SidebarFooter>
  </Sidebar>
</template>
