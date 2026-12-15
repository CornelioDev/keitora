<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The Add application dialog (docs/ui-stack.md, "MVP screens", 5; mockup
  docs/assets/mockups/05-add-application.png): a `Command` search over the
  apps `list_installed_apps` offers, in "Running" and "Installed" groups,
  plus "Browse for .exe…" for any other program. Each row is an option of
  a multi-select listbox, with a letter avatar, the app's name and its
  executable; names and paths are shown as text only.

  The list. Every page is read each time the dialog opens, following
  `next_offset` up to a bound (useInstalledApps). An app without a path is
  left out: it would be added by its file name alone, which blocks every
  program of that name. An app the list already has (lib/apps.ts,
  `isInList`) is ticked, can't be chosen, and says so.

  Browse. `pick_executable` opens Windows' own dialog and returns a path,
  or `null` if the user cancelled, which changes nothing. A path the
  service would refuse (not a drive path to an `.exe`, too long) is
  refused here with a message, and so is a failed `pick_executable`; any
  other becomes a row named after its file, under "Chosen files" at the
  top, ticked unless the list already has it.

  Adding. "Add N" hands every ticked app, as a target with its name, file
  name and path, to `submit`, which sends the whole list once through the
  page's one saving path. The dialog closes once the service took it; if it
  didn't, `error` says why and the selection stays. Cancel, Escape and the
  close button send nothing. While `locked` (a strict session), nothing can
  be added and the dialog closes.
-->
<script setup lang="ts">
import { FolderOpenIcon, XIcon } from "@lucide/vue";
import { computed, ref, useId, watch } from "vue";
import { useI18n } from "vue-i18n";

import { Button } from "@/components/ui/button";
import {
  Command,
  CommandEmpty,
  CommandGroup,
  CommandInput,
  CommandList,
} from "@/components/ui/command";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useInstalledApps } from "@/composables/useInstalledApps";
import {
  appTargetOf,
  browsedApp,
  isInList,
  pathKey,
  type PickedApp,
} from "@/lib/apps";
import { appsOf, type AppTarget } from "@/lib/blocklist";
import { pickExecutable } from "@/services/ipc";
import type { Blocklist } from "@/services/types";

import AppOption from "./AppOption.vue";

const props = defineProps<{
  /** The list the apps are added to, with its targets. */
  list: Blocklist;
  /**
   * Adds the targets to the list and sends it; resolves to whether the
   * service took it.
   */
  submit: (targets: AppTarget[]) => Promise<boolean>;
  /** Why the last save failed, already translated. */
  error: string | null;
  /** Whether editing is unavailable now (a strict session runs). */
  locked: boolean;
}>();

/** Whether the dialog is open. */
const open = defineModel<boolean>("open", { required: true });

const { t } = useI18n();
const ids = { search: useId() };

/** One app the dialog shows. */
interface Row extends PickedApp {
  /** Its path, ignoring case: two rows never share one. */
  key: string;
  /** Where it is listed. */
  group: "browsed" | "running" | "installed";
  /** Whether the list already has it. */
  already: boolean;
}

const installed = useInstalledApps();
/** The apps chosen with Browse, in the order they were chosen. */
const browsed = ref<PickedApp[]>([]);
/** The keys of the rows the user ticked (never one the list already has). */
const chosen = ref<string[]>([]);
const saving = ref(false);
const picking = ref(false);
/** Why the last file chosen with Browse can't be added, translated. */
const browseError = ref<string | null>(null);
/** Whether the last save failed; `error` says why. */
const saveFailed = ref(false);

const listApps = computed(() => appsOf(props.list));

const rows = computed<Row[]>(() => {
  const seen = new Set<string>();
  const result: Row[] = [];
  const add = (app: PickedApp, group: Row["group"]): void => {
    const key = pathKey(app.path);
    if (seen.has(key)) return;
    seen.add(key);
    const already = isInList(listApps.value, app.path, app.exe);
    result.push({ ...app, key, group, already });
  };
  for (const app of browsed.value) add(app, "browsed");
  for (const item of installed.apps.value) {
    const path = item.path ?? null;
    const exe = item.windows_exe ?? null;
    // Never added by its file name alone.
    if (path === null || exe === null) continue;
    add({ name: item.name, exe, path }, item.running ? "running" : "installed");
  }
  return result;
});

const groups = computed(() => ({
  browsed: rows.value.filter((row) => row.group === "browsed"),
  running: rows.value.filter((row) => row.group === "running"),
  installed: rows.value.filter((row) => row.group === "installed"),
}));

/** The rows the user ticked, in the order shown. */
const chosenRows = computed(() =>
  rows.value.filter((row) => !row.already && chosen.value.includes(row.key)),
);

/** What the listbox shows ticked: the apps the list has, and those chosen. */
const ticked = computed(() =>
  rows.value
    .filter((row) => row.already || chosen.value.includes(row.key))
    .map((row) => row.key),
);

function onTicked(value: unknown): void {
  const keys = Array.isArray(value) ? value : [];
  const selectable = new Set(
    rows.value.filter((row) => !row.already).map((row) => row.key),
  );
  chosen.value = keys.filter(
    (key): key is string => typeof key === "string" && selectable.has(key),
  );
}

const unavailable = computed(
  () => props.locked || saving.value || chosenRows.value.length === 0,
);

const message = computed(() => {
  if (browseError.value !== null) return browseError.value;
  if (saveFailed.value) return props.error ?? t("blocklists.addApp.saveFailed");
  return null;
});

/** The groups, in order: the apps chosen with Browse first. */
const GROUPS = ["browsed", "running", "installed"] as const;

/**
 * Changes to remount the `Command` after Browse, which clears its search:
 * `CommandGroup` only checks its items when the search changes, so a row
 * or group that appeared while a search was typed would stay hidden.
 */
const commandKey = ref(0);

/** The props of a row's option. */
function optionOf(row: Row) {
  return {
    value: row.key,
    name: row.name,
    exe: row.exe,
    path: row.path,
    ticked: row.already || chosen.value.includes(row.key),
    already: row.already,
  };
}

// --- Opening and closing -------------------------------------------------------

watch(
  open,
  (isOpen) => {
    browsed.value = [];
    chosen.value = [];
    browseError.value = null;
    saveFailed.value = false;
    if (isOpen) {
      void installed.load();
    } else {
      installed.stop();
    }
  },
  { immediate: true },
);

watch(
  () => props.locked,
  (locked) => {
    if (locked) open.value = false;
  },
);

// --- Browse --------------------------------------------------------------------

async function browse(): Promise<void> {
  if (picking.value || saving.value) return;
  picking.value = true;
  browseError.value = null;
  saveFailed.value = false;
  try {
    const path = await pickExecutable();
    if (path === null) return;
    const result = browsedApp(path);
    if (!result.ok) {
      browseError.value = t(`blocklists.addApp.pathErrors.${result.problem}`);
      return;
    }
    const key = pathKey(result.app.path);
    const row = rows.value.find((existing) => existing.key === key);
    if (row === undefined) browsed.value = [...browsed.value, result.app];
    const already =
      row?.already ?? isInList(listApps.value, path, result.app.exe);
    if (!already && !chosen.value.includes(key)) {
      chosen.value = [...chosen.value, key];
    }
    commandKey.value += 1;
  } catch {
    browseError.value = t("blocklists.addApp.pathErrors.pickFailed");
  } finally {
    picking.value = false;
  }
}

// --- Add -----------------------------------------------------------------------

async function add(): Promise<void> {
  if (unavailable.value) return;
  saving.value = true;
  browseError.value = null;
  saveFailed.value = false;
  try {
    const added = await props.submit(chosenRows.value.map(appTargetOf));
    if (added) {
      open.value = false;
    } else {
      saveFailed.value = true;
    }
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent :show-close-button="false" class="gap-3 sm:max-w-lg">
      <DialogHeader class="flex-row items-center justify-between gap-4">
        <DialogTitle class="text-lg font-semibold">
          {{ t("blocklists.addApp.title") }}
        </DialogTitle>
        <DialogClose as-child>
          <Button
            variant="ghost"
            size="icon-sm"
            :aria-label="t('blocklists.addApp.close')"
          >
            <XIcon aria-hidden="true" />
          </Button>
        </DialogClose>
      </DialogHeader>
      <DialogDescription class="sr-only">
        {{ t("blocklists.addApp.description", { name: list.name }) }}
      </DialogDescription>

      <Command
        :key="commandKey"
        multiple
        :model-value="ticked"
        class="h-auto bg-transparent p-0"
        @update:model-value="onTicked"
      >
        <label :for="ids.search" class="sr-only">
          {{ t("blocklists.addApp.search") }}
        </label>
        <!-- Read-only until the apps are read, for the reason of `commandKey`. -->
        <CommandInput
          :id="ids.search"
          :placeholder="t('blocklists.addApp.searchPlaceholder')"
          :readonly="installed.status.value !== 'success'"
          autocomplete="off"
        />

        <p
          v-if="installed.status.value === 'pending'"
          aria-busy="true"
          class="text-muted-foreground px-2 py-6 text-center"
        >
          {{ t("blocklists.addApp.loading") }}
        </p>
        <div
          v-else-if="installed.status.value === 'error'"
          class="flex flex-col items-center gap-3 px-2 py-6 text-center"
        >
          <p role="alert" class="text-destructive">
            {{ t("blocklists.addApp.unavailable") }}
          </p>
          <Button variant="outline" @click="installed.load()">
            {{ t("blocklists.addApp.retry") }}
          </Button>
        </div>
        <p
          v-else-if="rows.length === 0"
          class="text-muted-foreground px-2 py-6 text-center"
        >
          {{ t("blocklists.addApp.none") }}
        </p>

        <CommandList
          v-show="rows.length > 0"
          :aria-label="t('blocklists.addApp.listLabel')"
          class="mt-2 max-h-[min(22rem,50vh)]"
        >
          <CommandEmpty class="text-muted-foreground">
            {{ t("blocklists.addApp.noResults") }}
          </CommandEmpty>
          <template v-for="group in GROUPS" :key="group">
            <CommandGroup
              v-if="groups[group].length > 0"
              :heading="t(`blocklists.addApp.groups.${group}`)"
              class="**:data-[slot=command-group-heading]:text-muted-foreground px-0 **:data-[slot=command-group-heading]:px-2 **:data-[slot=command-group-heading]:py-1.5 **:data-[slot=command-group-heading]:text-xs **:data-[slot=command-group-heading]:font-medium **:data-[slot=command-group-heading]:tracking-wide **:data-[slot=command-group-heading]:uppercase"
            >
              <AppOption
                v-for="row in groups[group]"
                :key="row.key"
                v-bind="optionOf(row)"
              />
            </CommandGroup>
          </template>
        </CommandList>
      </Command>

      <p v-if="message !== null" role="alert" class="text-destructive text-sm">
        {{ message }}
      </p>

      <DialogFooter class="items-center sm:justify-between">
        <Button
          variant="ghost"
          class="aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
          :aria-disabled="picking || saving ? 'true' : undefined"
          @click="browse"
        >
          <FolderOpenIcon aria-hidden="true" />
          {{ t("blocklists.addApp.browse") }}
        </Button>
        <div class="flex flex-col-reverse gap-2 sm:flex-row">
          <DialogClose as-child>
            <Button variant="outline">
              {{ t("blocklists.addApp.cancel") }}
            </Button>
          </DialogClose>
          <Button
            class="aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
            :aria-disabled="unavailable ? 'true' : undefined"
            @click="add"
          >
            {{ t("blocklists.addApp.add", chosenRows.length) }}
          </Button>
        </div>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
