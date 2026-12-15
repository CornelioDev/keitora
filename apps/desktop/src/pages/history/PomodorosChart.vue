<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->

<!--
  The pomodoros of each day, as bars (shadcn-vue `Chart`, on Unovis), oldest
  first and today last (mockup docs/assets/mockups/06-history.png): the
  count above each bar, the day under it.

  Unovis draws only the bars. The counts and the days are the component's
  own text, in a grid with one column per day laid over the chart: the x
  domain runs from half a day before the first to half a day after the
  last, so each bar is centered in its column, and the y domain starts at
  0, so a count sits at its bar's height. Unovis' axes are left out: they
  measure text with SVG layout calls, which the tests' DOM doesn't have.
  There is no tooltip either: the counts are already shown, and shadcn-vue's
  tooltip renders an HTML string.

  The drawing is hidden from screen readers; an ordered list, visually
  hidden and named by the card's heading, says the same in words: each day
  and its count.
-->
<script setup lang="ts">
import { VisGroupedBar, VisXYContainer } from "@unovis/vue";
import { computed } from "vue";
import { useI18n } from "vue-i18n";

import { ChartContainer, type ChartConfig } from "@/components/ui/chart";

const props = defineProps<{
  /** Local midnight of each day, oldest first, today last. */
  days: number[];
  /** The pomodoros of each day, in the same order. */
  counts: number[];
  /** The id of the heading that names the chart. */
  labelledBy: string;
}>();

const { t, locale } = useI18n();

/** One bar: the day's place in the range and its count. */
interface Bar {
  index: number;
  count: number;
}

/** Up to this many days, every day is labeled and every count shown. */
const LABEL_EVERY_DAY = 7;
/** Past that, one day in this many is labeled, counting back from today. */
const LABEL_STEP = 5;

// --chart-1 is the focus color (src/styles/tokens.css).
const config = {
  count: { color: "var(--chart-1)" },
} satisfies ChartConfig;

const bars = computed<Bar[]>(() =>
  props.days.map((_, index) => ({ index, count: props.counts[index] ?? 0 })),
);

const lastIndex = computed(() => props.days.length - 1);
const everyDay = computed(() => props.days.length <= LABEL_EVERY_DAY);

const xDomain = computed<[number, number]>(() => [
  -0.5,
  props.days.length - 0.5,
]);
const highest = computed(() => Math.max(1, ...props.counts));
const yDomain = computed<[number, number]>(() => [0, highest.value]);

/** One equal column per day, the same width as a bar's share of the chart. */
const columns = computed(() => ({
  gridTemplateColumns: `repeat(${props.days.length}, minmax(0, 1fr))`,
}));

/** Where a count goes: just above its bar. */
function countPlace(count: number): Record<string, string> {
  return { bottom: `calc(${(count / highest.value) * 100}% + 0.25rem)` };
}

/** The name of a day: "Today" for the last one, else the date's. */
function dayName(index: number, format: Intl.DateTimeFormat): string {
  if (index === lastIndex.value) return t("history.today");
  const start = props.days[index];
  return start === undefined ? "" : format.format(new Date(start));
}

/** Under the bars: the weekday's initial for a week, the date for a month. */
const shortDay = computed(
  () =>
    new Intl.DateTimeFormat(
      locale.value,
      everyDay.value ? { weekday: "narrow" } : { day: "numeric" },
    ),
);
/** In the text alternative: the whole date, so no two days read the same. */
const longDay = computed(
  () =>
    new Intl.DateTimeFormat(locale.value, {
      weekday: "long",
      month: "long",
      day: "numeric",
    }),
);

/** What each column shows: the count above the bar, the day under it. */
const labels = computed(() =>
  bars.value.map((bar) => ({
    index: bar.index,
    count: everyDay.value || bar.count > 0 ? String(bar.count) : "",
    place: countPlace(bar.count),
    day:
      everyDay.value || (lastIndex.value - bar.index) % LABEL_STEP === 0
        ? dayName(bar.index, shortDay.value)
        : "",
    isToday: bar.index === lastIndex.value,
  })),
);

const entries = computed(() =>
  bars.value.map((bar) =>
    t(
      "history.dayEntry",
      { day: dayName(bar.index, longDay.value), n: bar.count },
      bar.count,
    ),
  ),
);
</script>

<template>
  <div>
    <div aria-hidden="true" class="flex flex-col gap-2">
      <!-- The top padding leaves room for the count above the highest bar. -->
      <div class="h-48 pt-5">
        <div class="relative h-full">
          <ChartContainer :config="config" class="aspect-auto h-full">
            <VisXYContainer
              :data="bars"
              :x-domain="xDomain"
              :y-domain="yDomain"
            >
              <VisGroupedBar
                :x="(bar: Bar) => bar.index"
                :y="(bar: Bar) => bar.count"
                :color="config.count.color"
                :group-padding="0.3"
                :group-max-width="48"
                :rounded-corners="4"
              />
            </VisXYContainer>
          </ChartContainer>
          <div
            class="pointer-events-none absolute inset-0 grid"
            :style="columns"
          >
            <div v-for="label in labels" :key="label.index" class="relative">
              <span
                class="absolute inset-x-0 text-center text-xs tabular-nums"
                :style="label.place"
              >
                {{ label.count }}
              </span>
            </div>
          </div>
        </div>
      </div>
      <div class="grid text-xs" :style="columns">
        <span
          v-for="label in labels"
          :key="label.index"
          class="flex whitespace-nowrap"
          :class="[
            label.isToday && !everyDay ? 'justify-end' : 'justify-center',
            label.isToday
              ? 'text-foreground font-semibold'
              : 'text-muted-foreground',
          ]"
        >
          {{ label.day }}
        </span>
      </div>
    </div>
    <ol :aria-labelledby="labelledBy" class="sr-only">
      <li v-for="(entry, index) in entries" :key="index">{{ entry }}</li>
    </ol>
  </div>
</template>
