<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The Blocklists screen (docs/ui-stack.md, "MVP screens", 4; mockups
  docs/assets/mockups/04-blocklists-*.png): New list above, the lists on
  the left with their sites and apps counted from `get_blocklist`, and the
  selected one on the right (blocklists/BlocklistDetail.vue). The first
  list is selected until the user picks another.

  Changes. The protocol replaces a list as a whole, so every edit sends the
  whole list with `upsert_blocklist`, and the page then reads the lists
  again (useBlocklists); nothing changes on screen before the service took
  it. A refused edit leaves the list as it was and says why.

  Strict mode. While a strict session runs, the service refuses to edit
  any blocklist, so every edit control here is unavailable and a notice
  says until when (an estimate; pauses and sleep don't count). Viewing
  still works. This is a courtesy: the service is the authority, and a
  `strict_session_locked` answer shows its own message.

  New list ids are random UUIDs made here; colors come from the app's
  palette (lib/blocklist.ts).
-->
<script setup lang="ts">
import { LockIcon, PlusIcon } from "@lucide/vue";
import { computed, ref, useId } from "vue";
import { useI18n } from "vue-i18n";

import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { useBlocklistDetails } from "@/composables/useBlocklistDetails";
import { useBlocklists } from "@/composables/useBlocklists";
import { useStrictLock } from "@/composables/useStrictLock";
import { useTimeFormat } from "@/composables/useTimeFormat";
import {
  appsOf,
  editErrorKey,
  emptyList,
  newListColor,
  newListId,
  renamed,
  sitesOf,
} from "@/lib/blocklist";
import type { Blocklist, BlocklistSummary } from "@/services/types";

import BlocklistDetail from "./blocklists/BlocklistDetail.vue";
import BlocklistNameDialog from "./blocklists/BlocklistNameDialog.vue";
import DeleteBlocklistDialog from "./blocklists/DeleteBlocklistDialog.vue";

const { t } = useI18n();
const { formatTimeOfDay, shownHour } = useTimeFormat();
const {
  data: summaries,
  status: listStatus,
  upsertBlocklist,
  deleteBlocklist,
} = useBlocklists();
const { locked, endsAt } = useStrictLock();

const ids = { lockedHint: useId(), listsLabel: useId() };

const lists = computed<BlocklistSummary[]>(() => summaries.value ?? []);
const details = useBlocklistDetails(
  computed(() => lists.value.map((list) => list.id)),
);

// --- Selection ---------------------------------------------------------------

const chosenId = ref<string | null>(null);

/** The list shown: the one chosen, or else the first. */
const selected = computed<BlocklistSummary | null>(
  () =>
    lists.value.find((list) => list.id === chosenId.value) ??
    lists.value[0] ??
    null,
);
const selectedDetail = computed(() =>
  selected.value === null ? undefined : details.value.get(selected.value.id),
);

function select(id: string): void {
  if (id !== selected.value?.id) editError.value = null;
  chosenId.value = id;
}

/** "3 sites · 2 apps", or a placeholder while the list is read. */
function countsOf(id: string): string {
  const detail = details.value.get(id);
  if (detail?.status === "error") return t("blocklists.countsUnavailable");
  const list = detail?.data;
  if (list === undefined) return t("blocklists.countsLoading");
  return t("blocklists.counts", {
    sites: t("blocklists.sites", sitesOf(list).length),
    apps: t("blocklists.apps", appsOf(list).length),
  });
}

/** The color of a list's swatch, if it is a `#rrggbb` color. */
function swatchStyle(color: string): Record<string, string> {
  return /^#[0-9a-f]{6}$/i.test(color) ? { backgroundColor: color } : {};
}

// --- The strict lock ------------------------------------------------------

const lockedText = computed(() => {
  const end = endsAt.value;
  if (end === null) return t("blocklists.locked.untilUnknown");
  return t(
    "blocklists.locked.until",
    { time: formatTimeOfDay(end) },
    shownHour(end),
  );
});

// --- Editing the selected list ------------------------------------------------

/** Why the last edit of the selected list failed, translated. */
const editError = ref<string | null>(null);
const saving = ref(false);

function errorText(error: unknown): string {
  return t(`blocklists.errors.${editErrorKey(error)}`);
}

/** Sends an edited list; resolves to whether the service took it. */
async function save(list: Blocklist): Promise<boolean> {
  if (locked.value || saving.value) return false;
  saving.value = true;
  try {
    await upsertBlocklist(list);
    editError.value = null;
    return true;
  } catch (error) {
    editError.value = errorText(error);
    return false;
  } finally {
    saving.value = false;
  }
}

// --- New list and rename ------------------------------------------------------

const nameDialog = ref<"new" | "rename" | null>(null);
const nameDialogOpen = computed({
  get: () => nameDialog.value !== null,
  set: (open) => {
    if (!open) nameDialog.value = null;
  },
});
const dialogPending = ref(false);
const dialogError = ref<string | null>(null);

function openNameDialog(mode: "new" | "rename"): void {
  if (locked.value) return;
  if (mode === "rename" && selectedDetail.value?.data === undefined) return;
  dialogError.value = null;
  nameDialog.value = mode;
}

const nameDialogText = computed(() =>
  nameDialog.value === "rename"
    ? {
        title: t("blocklists.nameDialog.renameTitle", {
          name: selected.value?.name ?? "",
        }),
        description: t("blocklists.nameDialog.renameDescription"),
        confirm: t("blocklists.nameDialog.save"),
        initial: selected.value?.name ?? "",
      }
    : {
        title: t("blocklists.nameDialog.newTitle"),
        description: t("blocklists.nameDialog.newDescription"),
        confirm: t("blocklists.nameDialog.create"),
        initial: "",
      },
);

/** Runs a dialog's request, and closes it once it succeeded. */
async function runDialog(
  request: () => Promise<void>,
  close: () => void,
): Promise<void> {
  if (locked.value || dialogPending.value) return;
  dialogPending.value = true;
  dialogError.value = null;
  try {
    await request();
    close();
  } catch (error) {
    dialogError.value = errorText(error);
  } finally {
    dialogPending.value = false;
  }
}

function onName(name: string): void {
  const mode = nameDialog.value;
  const current = selectedDetail.value?.data;
  void runDialog(
    async () => {
      if (mode === "rename" && current !== undefined) {
        await upsertBlocklist(renamed(current, name));
      } else if (mode === "new") {
        const id = newListId(lists.value.map((list) => list.id));
        const color = newListColor(lists.value.map((list) => list.color));
        await upsertBlocklist(emptyList({ id, name, color }));
        select(id);
      }
    },
    () => {
      nameDialog.value = null;
    },
  );
}

// --- Delete -------------------------------------------------------------------

const deleting = ref<BlocklistSummary | null>(null);
const deleteOpen = computed({
  get: () => deleting.value !== null,
  set: (open) => {
    if (!open) deleting.value = null;
  },
});

function openDelete(): void {
  if (locked.value || selected.value === null) return;
  dialogError.value = null;
  deleting.value = selected.value;
}

function onDelete(): void {
  const list = deleting.value;
  if (list === null) return;
  void runDialog(
    () => deleteBlocklist(list.id),
    () => {
      deleting.value = null;
    },
  );
}
</script>

<template>
  <div class="flex flex-col gap-6 @container">
    <div class="flex items-center justify-between gap-4">
      <h1 class="font-heading text-2xl font-semibold">
        {{ t("screens.blocklists") }}
      </h1>
      <Button
        variant="outline"
        size="lg"
        class="h-10 px-4 aria-disabled:cursor-not-allowed aria-disabled:opacity-50"
        :aria-disabled="locked ? 'true' : undefined"
        :aria-describedby="locked ? ids.lockedHint : undefined"
        @click="openNameDialog('new')"
      >
        <PlusIcon aria-hidden="true" />
        {{ t("blocklists.newList") }}
      </Button>
    </div>

    <Card
      v-if="locked"
      class="ring-strict/50 dark:bg-strict/10 flex-row items-center gap-3 px-4"
    >
      <LockIcon class="text-strict size-5 shrink-0" aria-hidden="true" />
      <p :id="ids.lockedHint" class="min-w-0 flex-1">
        <span class="text-strict-text font-semibold">
          {{ t("blocklists.locked.title") }}
        </span>
        {{ lockedText }}
      </p>
    </Card>

    <p v-if="listStatus === 'pending'" class="text-muted-foreground">
      {{ t("blocklists.loading") }}
    </p>
    <p v-else-if="listStatus === 'error'" role="alert" class="text-destructive">
      {{ t("blocklists.unavailable") }}
    </p>
    <p v-else-if="lists.length === 0" class="text-muted-foreground">
      {{ t("blocklists.empty") }}
    </p>

    <div
      v-else
      class="grid items-start gap-6 @xl:grid-cols-[minmax(0,14rem)_1fr]"
    >
      <nav :aria-labelledby="ids.listsLabel">
        <h2 :id="ids.listsLabel" class="sr-only">
          {{ t("blocklists.listsLabel") }}
        </h2>
        <ul class="flex flex-col gap-1">
          <li v-for="list in lists" :key="list.id">
            <button
              type="button"
              class="hover:bg-muted focus-visible:ring-ring/50 flex w-full items-start gap-3 rounded-xl border border-transparent px-4 py-3 text-left outline-none focus-visible:ring-3"
              :class="list.id === selected?.id ? 'bg-card border-border' : ''"
              :aria-current="list.id === selected?.id ? 'true' : undefined"
              @click="select(list.id)"
            >
              <span
                class="mt-1.5 size-3 shrink-0 rounded"
                :style="swatchStyle(list.color)"
                aria-hidden="true"
              />
              <span class="flex min-w-0 flex-col">
                <span class="truncate font-medium">{{ list.name }}</span>
                <span class="text-muted-foreground text-sm">
                  {{ countsOf(list.id) }}
                </span>
              </span>
            </button>
          </li>
        </ul>
      </nav>

      <BlocklistDetail
        v-if="selectedDetail?.data !== undefined"
        :key="selectedDetail.data.id"
        :list="selectedDetail.data"
        :save="save"
        :locked="locked"
        :locked-hint="ids.lockedHint"
        :error="editError"
        @rename="openNameDialog('rename')"
        @delete="openDelete"
      />
      <p
        v-else-if="selectedDetail?.status === 'error'"
        role="alert"
        class="text-destructive"
      >
        {{ t("blocklists.detailUnavailable") }}
      </p>
      <p v-else class="text-muted-foreground">
        {{ t("blocklists.loadingDetail") }}
      </p>
    </div>

    <BlocklistNameDialog
      v-model:open="nameDialogOpen"
      :title="nameDialogText.title"
      :description="nameDialogText.description"
      :confirm-label="nameDialogText.confirm"
      :initial-name="nameDialogText.initial"
      :pending="dialogPending"
      :error="dialogError"
      @submit="onName"
    />
    <DeleteBlocklistDialog
      v-model:open="deleteOpen"
      :name="deleting?.name ?? ''"
      :pending="dialogPending"
      :error="dialogError"
      @confirm="onDelete"
    />
  </div>
</template>
