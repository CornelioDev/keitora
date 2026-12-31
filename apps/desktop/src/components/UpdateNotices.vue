<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The check for new versions (docs/ui-stack.md, "Custom components"; T-6.20,
  ADR-0045), above every screen: the question whether the app may ask GitHub,
  until it is answered, and the notice of a newer version. Neither blocks
  the app. The same answer is changed in Settings.

  The notice's container is always there, so that a screen reader announces
  what appears in it.
-->
<script setup lang="ts">
import { useId } from "vue";
import { useI18n } from "vue-i18n";

import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { useUpdateCheck } from "@/composables/useUpdateCheck";
import { openReleasesPage } from "@/services/ipc";
import { usePreferencesStore } from "@/stores/preferences";

const { t } = useI18n();
const preferences = usePreferencesStore();
const { version } = useUpdateCheck();

const ids = { question: useId(), notice: useId() };

function onOpenReleases(): void {
  openReleasesPage().catch(() => {
    // The notice stays, so the button can be pressed again.
  });
}

function onDismiss(): void {
  if (version.value !== null) preferences.dismissVersion(version.value);
}
</script>

<template>
  <section
    v-if="preferences.updateCheck === null"
    :aria-labelledby="ids.question"
    class="shrink-0 px-4 py-2"
  >
    <Card class="flex-row flex-wrap items-center gap-3 px-4 py-3">
      <div class="min-w-64 flex-1">
        <h2 :id="ids.question" class="font-medium">
          {{ t("updates.question.title") }}
        </h2>
        <p class="text-muted-foreground">
          {{ t("updates.question.description") }}
        </p>
      </div>
      <div class="flex gap-2">
        <Button @click="preferences.setUpdateCheck('on')">
          {{ t("updates.question.yes") }}
        </Button>
        <Button variant="outline" @click="preferences.setUpdateCheck('off')">
          {{ t("updates.question.no") }}
        </Button>
      </div>
    </Card>
  </section>

  <div aria-live="polite" class="shrink-0">
    <section
      v-if="version !== null"
      :aria-labelledby="ids.notice"
      class="px-4 py-2"
    >
      <Card class="flex-row flex-wrap items-center gap-3 px-4 py-3">
        <div class="min-w-64 flex-1">
          <h2 :id="ids.notice" class="font-medium">
            {{ t("updates.notice.title") }}
          </h2>
          <p class="text-muted-foreground">
            {{ t("updates.notice.description", { version }) }}
          </p>
        </div>
        <div class="flex gap-2">
          <Button @click="onOpenReleases">
            {{ t("updates.notice.open") }}
          </Button>
          <Button variant="outline" @click="onDismiss">
            {{ t("updates.notice.dismiss") }}
          </Button>
        </div>
      </Card>
    </section>
  </div>
</template>
