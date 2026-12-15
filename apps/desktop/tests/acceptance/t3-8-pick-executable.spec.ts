// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-3.8, the new Tauri command `pick_executable` behind
// "Browse for .exe…" in the Add application dialog. Test depth: critical (it
// adds a command to the app's surface). The command opens the native
// open-file dialog, filtered to `.exe`, from the Rust side, and returns the
// chosen full path, or `null` when the user cancels; the frontend gets no
// dialog permission of its own (orchestrator's decision for T-3.8).
//
// The native dialog can't be driven in a test, so there is no Rust
// acceptance test: invoking the command through Tauri's mock runtime would
// open a real dialog and wait for a person. What can be checked is here; the
// binding's name and arguments are also in the amended
// t3-1-bindings.spec.ts (AC-11a, AC-11b), the committed bindings are checked
// against the Rust code by acceptance_t3_1.rs (AC-11), and the UI's handling
// of a path or `null` is in t3-8-add-application.spec.ts (AC-5).
//
//  - AC-5a `commands.pickExecutable()` takes nothing the frontend could use
//    to steer the dialog (no start folder, filter or title), invokes
//    `pick_executable`, and resolves to the chosen path or `null`
//      the_pick_executable_binding_takes_no_argument_and_invokes_pick_executable
//      the_pick_executable_binding_resolves_to_the_chosen_path_or_null
//  - AC-5b the frontend gets no dialog or file system permission and no
//    dialog API: no capability grants a `dialog:` or `fs:` permission, and
//    the frontend neither depends on nor imports `@tauri-apps/plugin-dialog`
//      the_frontend_gets_no_dialog_permission_and_no_dialog_api

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { beforeEach, describe, expect, expectTypeOf, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn(
    async (
      command: string,
      args?: Record<string, unknown>,
    ): Promise<unknown> => {
      void command;
      void args;
      return null;
    },
  ),
}));

vi.mock("@tauri-apps/api/core", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@tauri-apps/api/core")>()),
  invoke: tauri.invoke,
}));

import { commands } from "@/services/bindings";

type Commands = typeof commands;
type Resolved<K extends keyof Commands> = Commands[K] extends (
  ...args: never[]
) => Promise<infer R>
  ? R
  : never;
type Unwrap<R> = R extends { status: "ok"; data: infer D }
  ? D
  : R extends { status: "error"; error: unknown }
    ? never
    : R;

const appRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

/** The value a command resolved to, unwrapped if tauri-specta wraps it. */
function unwrap(value: unknown): unknown {
  if (typeof value === "object" && value !== null && "status" in value) {
    const result = value as { status: string; data?: unknown };
    expect(result.status, "the command succeeded").toBe("ok");
    return result.data;
  }
  return value;
}

/** Every file below `directory`, recursively. */
function filesIn(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true, recursive: true })
    .filter((entry) => entry.isFile())
    .map((entry) => join(entry.parentPath, entry.name));
}

beforeEach(() => {
  tauri.invoke.mockClear();
});

describe("the pick_executable command (T-3.8, AC-5)", () => {
  it("the_pick_executable_binding_takes_no_argument_and_invokes_pick_executable", async () => {
    // Nothing but Tauri's own invoke options, as `getState`.
    expectTypeOf<Parameters<Commands["pickExecutable"]>>().toEqualTypeOf<
      Parameters<Commands["getState"]>
    >();

    await commands.pickExecutable();

    expect(tauri.invoke).toHaveBeenCalledTimes(1);
    const [command, args] = tauri.invoke.mock.calls[0] ?? [];
    expect(command).toBe("pick_executable");
    expect(args ?? {}, "no argument reaches the command").toEqual({});
  });

  it("the_pick_executable_binding_resolves_to_the_chosen_path_or_null", async () => {
    expectTypeOf<Unwrap<Resolved<"pickExecutable">>>().toEqualTypeOf<
      string | null
    >();
    const chosen = "D:\\Games\\Hollow Knight\\hollow_knight.exe";

    tauri.invoke.mockResolvedValueOnce(chosen);
    expect(unwrap(await commands.pickExecutable())).toBe(chosen);

    tauri.invoke.mockResolvedValueOnce(null);
    expect(
      unwrap(await commands.pickExecutable()),
      "null when the user cancels",
    ).toBeNull();
  });

  it("the_frontend_gets_no_dialog_permission_and_no_dialog_api", () => {
    const capabilities = join(appRoot, "src-tauri", "capabilities");
    expect(existsSync(capabilities)).toBe(true);
    for (const file of filesIn(capabilities)) {
      const capability = JSON.parse(readFileSync(file, "utf8")) as {
        permissions?: (string | { identifier?: string })[];
      };
      for (const permission of capability.permissions ?? []) {
        const id =
          typeof permission === "string"
            ? permission
            : (permission.identifier ?? "");
        expect(
          id,
          `${file}: the frontend never opens a dialog or reads files itself`,
        ).not.toMatch(/^(dialog|fs)(:|$)/);
      }
    }

    const manifest = JSON.parse(
      readFileSync(join(appRoot, "package.json"), "utf8"),
    ) as Record<string, Record<string, string> | undefined>;
    for (const field of [
      "dependencies",
      "devDependencies",
      "optionalDependencies",
    ]) {
      expect(Object.keys(manifest[field] ?? {})).not.toContain(
        "@tauri-apps/plugin-dialog",
      );
    }

    for (const file of filesIn(join(appRoot, "src"))) {
      if (!/\.(ts|vue|js|mjs)$/.test(file)) continue;
      expect(
        readFileSync(file, "utf8"),
        `${file} must not use the dialog plugin's frontend API`,
      ).not.toMatch(/@tauri-apps\/plugin-dialog|plugin:dialog\|/);
    }
  });
});
