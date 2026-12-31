// SPDX-License-Identifier: MIT OR Apache-2.0

import { flushPromises } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { effectScope } from "vue";

const hoisted = vi.hoisted(() => ({ listAppsToClose: vi.fn() }));
vi.mock("@/services/ipc", () => ({ listAppsToClose: hoisted.listAppsToClose }));

import { APPS_TO_CLOSE_LIMIT_MS, useAppsToClose } from "./useAppsToClose";

/** Makes each question wait; the returned array holds what answers each. */
function holdAnswers(): ((names: string[]) => void)[] {
  const answers: ((names: string[]) => void)[] = [];
  hoisted.listAppsToClose.mockImplementation(
    () => new Promise<string[]>((resolve) => answers.push(resolve)),
  );
  return answers;
}

beforeEach(() => {
  vi.useFakeTimers();
  hoisted.listAppsToClose.mockReset();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("useAppsToClose", () => {
  it("holds the names the service answers", async () => {
    hoisted.listAppsToClose.mockResolvedValue(["Zoom", "Discord"]);
    const { names, asking, ask } = useAppsToClose();

    const answered = ask("work");
    expect(asking.value).toBe(true);
    expect(await answered).toBe(true);

    expect(hoisted.listAppsToClose).toHaveBeenCalledExactlyOnceWith("work");
    expect(names.value).toEqual(["Zoom", "Discord"]);
    expect(asking.value).toBe(false);
    expect(vi.getTimerCount(), "the limit's timer is cleared").toBe(0);
  });

  it("holds no names when they can't be read", async () => {
    hoisted.listAppsToClose.mockRejectedValue({ code: "internal" });
    const { names, asking, ask } = useAppsToClose();

    expect(await ask("work")).toBe(true);
    expect(names.value).toEqual([]);
    expect(asking.value).toBe(false);
  });

  it("goes on without the names after the limit, and ignores a late answer", async () => {
    const answers = holdAnswers();
    const { names, asking, ask } = useAppsToClose();

    const answered = ask("work");
    await vi.advanceTimersByTimeAsync(APPS_TO_CLOSE_LIMIT_MS - 1);
    expect(asking.value).toBe(true);
    await vi.advanceTimersByTimeAsync(1);
    expect(await answered).toBe(true);

    answers[0](["Zoom"]);
    await flushPromises();
    expect(names.value).toEqual([]);
    expect(asking.value).toBe(false);
  });

  it("only keeps the answer to the latest question", async () => {
    const answers = holdAnswers();
    const { names, ask } = useAppsToClose();

    const first = ask("work");
    const second = ask("social");
    answers[1](["Discord"]);
    answers[0](["Zoom"]);

    expect(await first).toBe(false);
    expect(await second).toBe(true);
    expect(names.value).toEqual(["Discord"]);
  });

  it("drops the question once stopped, or once its page is gone", async () => {
    const answers = holdAnswers();
    const scope = effectScope();
    const apps = scope.run(() => useAppsToClose());
    if (apps === undefined) throw new Error("the scope runs");

    const stopped = apps.ask("work");
    apps.stop();
    expect(apps.asking.value).toBe(false);
    answers[0](["Zoom"]);
    expect(await stopped).toBe(false);

    const gone = apps.ask("work");
    scope.stop();
    answers[1](["Zoom"]);
    expect(await gone).toBe(false);
    expect(apps.names.value).toEqual([]);
  });
});
