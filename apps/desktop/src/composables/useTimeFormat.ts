// SPDX-License-Identifier: MIT OR Apache-2.0

import { useI18n } from "vue-i18n";

import { splitMinutes } from "@/lib/time";

/**
 * Formats lengths of time and times of day in the app's current language,
 * for display only. Call it from a component's `setup()`.
 */
export function useTimeFormat() {
  const { t, locale } = useI18n();

  /** A length in whole minutes: `45 min`, `2 h`, `2 h 10 min`. */
  function formatDuration(totalMinutes: number): string {
    const { hours, minutes } = splitMinutes(totalMinutes);
    if (hours === 0) return t("duration.minutes", { minutes });
    if (minutes === 0) return t("duration.hours", { hours });
    return t("duration.hoursMinutes", { hours, minutes });
  }

  /** A time of day as the language writes it: `2:10 PM` (en), `14:10` (es). */
  function formatTimeOfDay(date: Date): string {
    return timeFormat().format(date);
  }

  /**
   * The hour that {@link formatTimeOfDay} shows for `date`: 1 for `1:05 PM`
   * (en) and `1:05` (es), 13 for `13:05` (es). Messages pass it as the
   * plural count, so Spanish can write "a la 1:05" but "a las 13:05".
   */
  function shownHour(date: Date): number {
    const hour = timeFormat()
      .formatToParts(date)
      .find((part) => part.type === "hour");
    return Number(hour?.value ?? date.getHours());
  }

  function timeFormat(): Intl.DateTimeFormat {
    return new Intl.DateTimeFormat(locale.value, { timeStyle: "short" });
  }

  return { formatDuration, formatTimeOfDay, shownHour };
}
