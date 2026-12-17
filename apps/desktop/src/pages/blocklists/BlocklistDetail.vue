<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The selected blocklist on the Blocklists page (mockups
  docs/assets/mockups/04-blocklists-*.png): its name and "…" menu (Rename,
  Delete), the Sites / Apps / Exceptions tabs with their counts, and the
  "keep blocking during breaks" switch at the bottom of the card. Every row
  is shown; a long list scrolls inside the card.

  Every edit is one whole list handed to `save` (lib/blocklist.ts builds it
  from the one shown, changed only as intended); the page sends it and
  reads the list again. Applications are added with the Add application
  dialog (AddApplicationDialog.vue, T-3.8), opened from the Apps tab.

  While `locked`, every edit control is unavailable and points at the
  page's explanation (`lockedHint`); the tabs still work, to view the list.
-->
<script setup lang="ts">
import {
  AppWindowIcon,
  CheckIcon,
  EllipsisIcon,
  GlobeIcon,
  PencilIcon,
  PlusIcon,
  Trash2Icon,
} from "@lucide/vue";
import { computed, ref, useId } from "vue";
import { useI18n } from "vue-i18n";

import TargetRow from "@/components/TargetRow.vue";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Switch } from "@/components/ui/switch";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  appsOf,
  sitesOf,
  withApps,
  withBreaks,
  withException,
  withSite,
  withoutException,
  withoutTarget,
  type AppTarget,
} from "@/lib/blocklist";
import { siteKind } from "@/lib/sitePattern";
import type { Blocklist, Target } from "@/services/types";

import AddApplicationDialog from "./AddApplicationDialog.vue";
import AddPatternForm from "./AddPatternForm.vue";

const props = defineProps<{
  /** The list shown, with its targets. */
  list: Blocklist;
  /** Sends the edited list; resolves to whether the service took it. */
  save: (list: Blocklist) => Promise<boolean>;
  /** Whether editing is unavailable now (a strict session runs). */
  locked: boolean;
  /** The id of the text that says why, while locked. */
  lockedHint: string;
  /** Why the last edit failed, already translated. */
  error: string | null;
}>();

const emit = defineEmits<{
  /** The user chose Rename in the menu. */
  rename: [];
  /** The user chose Delete in the menu. */
  delete: [];
}>();

const { t } = useI18n();

const tab = ref<"sites" | "apps" | "exceptions">("sites");
const ids = { breaksTitle: useId(), breaksDescription: useId() };

const sites = computed(() => sitesOf(props.list));
const apps = computed(() => appsOf(props.list));
const sitePatterns = computed(() => sites.value.map((site) => site.pattern));

/** The color of the list's swatch, if it is a `#rrggbb` color. */
const swatch = computed(() =>
  /^#[0-9a-f]{6}$/i.test(props.list.color)
    ? { backgroundColor: props.list.color }
    : {},
);

function executable(app: AppTarget): string {
  return app.ids.windows_exe ?? app.ids.windows_path ?? "";
}

function remove(target: Target): void {
  if (!props.locked) void props.save(withoutTarget(props.list, target));
}

function removeException(index: number): void {
  if (!props.locked) void props.save(withoutException(props.list, index));
}

function onBreaks(on: boolean): void {
  if (!props.locked) void props.save(withBreaks(props.list, on));
}

function addSite(pattern: string): Promise<boolean> {
  return props.save(withSite(props.list, pattern));
}

function addException(pattern: string): Promise<boolean> {
  return props.save(withException(props.list, pattern));
}

const addAppOpen = ref(false);

function openAddApp(): void {
  if (!props.locked) addAppOpen.value = true;
}

function addApps(targets: AppTarget[]): Promise<boolean> {
  return props.save(withApps(props.list, targets));
}
</script>

<template>
  <Card class="gap-4 px-6">
    <header class="flex items-center gap-3">
      <span
        class="size-3.5 shrink-0 rounded"
        :style="swatch"
        aria-hidden="true"
      />
      <h2 class="font-heading min-w-0 flex-1 truncate text-xl font-semibold">
        {{ list.name }}
      </h2>
      <DropdownMenu :modal="false">
        <DropdownMenuTrigger as-child :disabled="locked">
          <Button
            variant="ghost"
            size="icon"
            :aria-label="t('blocklists.actions', { name: list.name })"
            :aria-describedby="locked ? lockedHint : undefined"
          >
            <EllipsisIcon aria-hidden="true" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end">
          <DropdownMenuItem :disabled="locked" @select="emit('rename')">
            <PencilIcon aria-hidden="true" />
            {{ t("blocklists.rename") }}
          </DropdownMenuItem>
          <DropdownMenuItem
            variant="destructive"
            :disabled="locked"
            @select="emit('delete')"
          >
            <Trash2Icon aria-hidden="true" />
            {{ t("blocklists.delete") }}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </header>

    <p v-if="error !== null" role="alert" class="text-destructive text-sm">
      {{ error }}
    </p>

    <Tabs v-model="tab">
      <TabsList class="self-start">
        <TabsTrigger value="sites" class="text-foreground/65 px-3">
          {{ t("blocklists.tabs.sites", { n: sites.length }) }}
        </TabsTrigger>
        <TabsTrigger value="apps" class="text-foreground/65 px-3">
          {{ t("blocklists.tabs.apps", { n: apps.length }) }}
        </TabsTrigger>
        <TabsTrigger value="exceptions" class="text-foreground/65 px-3">
          {{ t("blocklists.tabs.exceptions", { n: list.exceptions.length }) }}
        </TabsTrigger>
      </TabsList>

      <TabsContent value="sites" class="flex flex-col gap-3 pt-2">
        <AddPatternForm
          :label="t('blocklists.addSite.label')"
          :placeholder="t('blocklists.addSite.placeholder')"
          :add-label="t('blocklists.addSite.add')"
          :taken="sitePatterns"
          :submit="addSite"
          :locked="locked"
          :locked-hint="lockedHint"
        />
        <ul v-if="sites.length > 0" class="max-h-[45vh] overflow-y-auto">
          <TargetRow
            v-for="(site, index) in sites"
            :key="`${index}-${site.pattern}`"
            :label="site.pattern"
            mono
            :badge="t(`blocklists.kinds.${siteKind(site.pattern)}`)"
            :remove-label="t('blocklists.remove', { item: site.pattern })"
            :locked="locked"
            :locked-hint="lockedHint"
            @remove="remove(site)"
          >
            <template #icon
              ><GlobeIcon class="size-5" aria-hidden="true"
            /></template>
          </TargetRow>
        </ul>
        <p v-else class="text-muted-foreground py-2">
          {{ t("blocklists.noSites") }}
        </p>
      </TabsContent>

      <TabsContent value="apps" class="flex flex-col gap-3 pt-2">
        <Button
          variant="outline"
          class="h-11 border-dashed aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
          :aria-disabled="locked ? 'true' : undefined"
          :aria-describedby="locked ? lockedHint : undefined"
          @click="openAddApp"
        >
          <PlusIcon aria-hidden="true" />
          {{ t("blocklists.addApp.open") }}
        </Button>
        <ul v-if="apps.length > 0" class="max-h-[45vh] overflow-y-auto">
          <TargetRow
            v-for="(app, index) in apps"
            :key="`${index}-${app.name}`"
            :label="app.name"
            :detail="executable(app)"
            :remove-label="t('blocklists.remove', { item: app.name })"
            :locked="locked"
            :locked-hint="lockedHint"
            @remove="remove(app)"
          >
            <template #icon>
              <AppWindowIcon class="size-5" aria-hidden="true" />
            </template>
          </TargetRow>
        </ul>
        <p v-else class="text-muted-foreground py-2">
          {{ t("blocklists.noApps") }}
        </p>
      </TabsContent>

      <TabsContent value="exceptions" class="flex flex-col gap-3 pt-2">
        <p class="text-muted-foreground">
          {{ t("blocklists.exceptionsHelp") }}
        </p>
        <AddPatternForm
          :label="t('blocklists.addException.label')"
          :placeholder="t('blocklists.addException.placeholder')"
          :add-label="t('blocklists.addException.add')"
          :taken="list.exceptions"
          :submit="addException"
          :locked="locked"
          :locked-hint="lockedHint"
        />
        <ul
          v-if="list.exceptions.length > 0"
          class="max-h-[45vh] overflow-y-auto"
        >
          <TargetRow
            v-for="(exception, index) in list.exceptions"
            :key="`${index}-${exception}`"
            :label="exception"
            mono
            :remove-label="t('blocklists.remove', { item: exception })"
            :locked="locked"
            :locked-hint="lockedHint"
            @remove="removeException(index)"
          >
            <template #icon>
              <CheckIcon class="text-break size-5" aria-hidden="true" />
            </template>
          </TargetRow>
        </ul>
        <p v-else class="text-muted-foreground py-2">
          {{ t("blocklists.noExceptions") }}
        </p>
      </TabsContent>
    </Tabs>

    <div class="flex items-center gap-4 border-t pt-4">
      <div class="flex min-w-0 flex-1 flex-col gap-0.5">
        <span :id="ids.breaksTitle" class="font-medium">
          {{ t("blocklists.breaks.title") }}
        </span>
        <span :id="ids.breaksDescription" class="text-muted-foreground text-sm">
          {{ t("blocklists.breaks.description") }}
        </span>
      </div>
      <Switch
        :model-value="list.block_during_breaks"
        :disabled="locked"
        :aria-labelledby="ids.breaksTitle"
        :aria-describedby="
          locked
            ? `${ids.breaksDescription} ${lockedHint}`
            : ids.breaksDescription
        "
        @update:model-value="onBreaks"
      />
    </div>

    <AddApplicationDialog
      v-model:open="addAppOpen"
      :list="list"
      :submit="addApps"
      :error="error"
      :locked="locked"
    />
  </Card>
</template>
