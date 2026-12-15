// SPDX-License-Identifier: MIT OR Apache-2.0

import { describe, expect, it } from "vitest";

import {
  MAX_APP_ID_BYTES,
  appTargetOf,
  avatarLetter,
  browsedApp,
  cutToBytes,
  fileNameOf,
  isInList,
} from "./apps";
import { MAX_NAME_BYTES, utf8Length, type AppTarget } from "./blocklist";

const STEAM: AppTarget = {
  kind: "app",
  name: "Steam",
  ids: { windows_exe: "steam.exe" },
};
const JOT: AppTarget = {
  kind: "app",
  name: "Jot",
  ids: { windows_exe: "jot.exe", windows_path: "C:\\Tools\\Jot\\jot.exe" },
};

describe("apps already in a list", () => {
  it("matches a target with a path by its path, ignoring case", () => {
    expect(isInList([JOT], "c:\\tools\\JOT\\Jot.exe", "Jot.exe")).toBe(true);
    expect(isInList([JOT], "D:\\Portable\\jot.exe", "jot.exe")).toBe(false);
  });

  it("matches a target without a path by its file name, ignoring case", () => {
    expect(isInList([STEAM], "E:\\Games\\Steam\\STEAM.EXE", "STEAM.EXE")).toBe(
      true,
    );
    expect(isInList([STEAM], "E:\\Games\\steamcmd.exe", "steamcmd.exe")).toBe(
      false,
    );
  });

  it("matches nothing in an empty list", () => {
    expect(isInList([], "C:\\a.exe", "a.exe")).toBe(false);
  });
});

describe("a file chosen with Browse", () => {
  it("becomes an app named after its file, without .exe", () => {
    const path = "D:\\Games\\Hollow Knight\\hollow_knight.EXE";
    expect(browsedApp(path)).toEqual({
      ok: true,
      app: { name: "hollow_knight", exe: "hollow_knight.EXE", path },
    });
  });

  it("keeps the file name as the name when it is only .exe", () => {
    expect(browsedApp("C:\\Odd\\.exe")).toEqual({
      ok: true,
      app: { name: ".exe", exe: ".exe", path: "C:\\Odd\\.exe" },
    });
  });

  it("refuses a path that isn't a drive path", () => {
    for (const path of [
      "\\\\server\\share\\tool.exe",
      "\\\\?\\C:\\tool.exe",
      "C:tool.exe",
      "tool.exe",
      "",
    ]) {
      expect(browsedApp(path), path).toEqual({
        ok: false,
        problem: "notADrivePath",
      });
    }
  });

  it("refuses a file that isn't an .exe", () => {
    for (const path of [
      "C:\\Tools\\readme.txt",
      "C:\\Tools\\",
      "C:\\a.exe\\b",
    ]) {
      expect(browsedApp(path), path).toEqual({
        ok: false,
        problem: "notAnExe",
      });
    }
  });

  it("refuses a path longer than the service accepts, in bytes", () => {
    const fits = `C:\\${"a".repeat(MAX_APP_ID_BYTES - 7)}.exe`;
    expect(utf8Length(fits)).toBe(MAX_APP_ID_BYTES);
    expect(browsedApp(fits).ok).toBe(true);
    // 615 characters, 1,215 bytes.
    const long = `C:\\${`${"é".repeat(120)}\\`.repeat(5)}jeu.exe`;
    expect(browsedApp(long)).toEqual({ ok: false, problem: "tooLong" });
  });

  it("refuses a path with a character the service refuses", () => {
    for (const char of ["\u0007", "\u202E", "\u2028", "\uFEFF"]) {
      expect(browsedApp(`C:\\a${char}b.exe`)).toEqual({
        ok: false,
        problem: "invalid",
      });
    }
  });

  it("cuts a long name to the service's limit on a character boundary", () => {
    const stem = "é".repeat(200); // 400 bytes
    const result = browsedApp(`C:\\${stem}.exe`);
    expect(result.ok).toBe(true);
    if (!result.ok) return;
    expect(utf8Length(result.app.name)).toBe(MAX_NAME_BYTES);
    expect(result.app.name).toBe("é".repeat(128));
    expect(result.app.exe).toBe(`${stem}.exe`);
  });
});

describe("helpers", () => {
  it("finds the file name after the last separator", () => {
    expect(fileNameOf("C:\\a\\b.exe")).toBe("b.exe");
    expect(fileNameOf("C:\\a/b.exe")).toBe("b.exe");
    expect(fileNameOf("b.exe")).toBe("b.exe");
  });

  it("never splits a character when cutting", () => {
    expect(cutToBytes("a😀b", 4)).toBe("a");
    expect(cutToBytes("a😀b", 5)).toBe("a😀");
    expect(cutToBytes("abc", 10)).toBe("abc");
  });

  it("makes a target with the name, file name and path", () => {
    expect(
      appTargetOf({ name: "Jot", exe: "jot.exe", path: "C:\\Jot\\jot.exe" }),
    ).toEqual({
      kind: "app",
      name: "Jot",
      ids: { windows_exe: "jot.exe", windows_path: "C:\\Jot\\jot.exe" },
    });
  });

  it("draws the avatar from the first letter or digit", () => {
    expect(avatarLetter("telegram Desktop")).toBe("T");
    expect(avatarLetter('<img src="x">')).toBe("I");
    expect(avatarLetter("7-Zip")).toBe("7");
    expect(avatarLetter("ñandú")).toBe("Ñ");
    expect(avatarLetter("★★", "zed.exe")).toBe("Z");
    expect(avatarLetter("★", "")).toBe("?");
  });
});
