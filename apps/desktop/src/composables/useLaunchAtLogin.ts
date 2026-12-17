// SPDX-License-Identifier: MIT OR Apache-2.0

import { onMounted, ref, type Ref } from "vue";

import { getLaunchAtLogin, setLaunchAtLogin } from "@/services/ipc";

/** What went wrong last, if anything. */
export type LaunchAtLoginFailure = "read" | "change";

/** The "Launch at login" switch's state, and how to change it. */
export interface LaunchAtLogin {
  /** Whether Windows starts the app at login; `null` until it is known. */
  enabled: Ref<boolean | null>;
  /** Whether a change is on its way to Windows. */
  changing: Ref<boolean>;
  /** Why the last read or change failed, or `null` if it didn't. */
  failure: Ref<LaunchAtLoginFailure | null>;
  /**
   * Asks Windows to start the app at login, or to stop doing so. The switch
   * shows the new value at once; if the change fails, `failure` says so and
   * the switch shows what Windows has again.
   */
  setEnabled: (value: boolean) => Promise<void>;
}

/**
 * Whether Windows starts the app at login (T-3.13). Windows keeps it, not
 * the app: it is read when the calling component is mounted and after a
 * failed change, and kept nowhere else. It never reaches the service, so a
 * strict session doesn't lock it.
 */
export function useLaunchAtLogin(): LaunchAtLogin {
  const enabled = ref<boolean | null>(null);
  const changing = ref(false);
  const failure = ref<LaunchAtLoginFailure | null>(null);

  /** Reads what Windows has; on failure, says so and keeps `fallback`. */
  async function read(fallback: boolean | null): Promise<void> {
    try {
      enabled.value = await getLaunchAtLogin();
    } catch {
      enabled.value = fallback;
      failure.value ??= "read";
    }
  }

  async function setEnabled(value: boolean): Promise<void> {
    if (changing.value) return;
    const before = enabled.value;
    changing.value = true;
    failure.value = null;
    enabled.value = value;
    try {
      await setLaunchAtLogin(value);
    } catch {
      failure.value = "change";
      await read(before);
    } finally {
      changing.value = false;
    }
  }

  onMounted(() => {
    void read(null);
  });

  return { enabled, changing, failure, setEnabled };
}
