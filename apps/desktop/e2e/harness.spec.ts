// SPDX-License-Identifier: MIT OR Apache-2.0
// @vitest-environment node

import { describe, expect, it } from "vitest";

import {
  edgeDriverUrl,
  listsDesktopApp,
  listsServicePipe,
  parseRegistryVersion,
  serviceEnv,
} from "./harness.ts";

describe("parseRegistryVersion", () => {
  it("reads the version from `reg query` output", () => {
    const output = [
      "",
      String.raw`HKEY_LOCAL_MACHINE\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}`,
      "    pv    REG_SZ    159.0.4402.55",
      "",
    ].join("\r\n");
    expect(parseRegistryVersion(output)).toBe("159.0.4402.55");
  });

  it.each([
    "",
    "    pv    REG_SZ    ",
    "    pv    REG_SZ    159.0.4402",
    "    pv    REG_SZ    159.0.4402.55/../x",
    "    name    REG_SZ    159.0.4402.55",
  ])("accepts only a four-part version (%j)", (output) => {
    expect(parseRegistryVersion(output)).toBeUndefined();
  });
});

describe("edgeDriverUrl", () => {
  it("points at Microsoft's download host over HTTPS", () => {
    expect(edgeDriverUrl("159.0.4402.55")).toBe(
      "https://msedgedriver.microsoft.com/159.0.4402.55/edgedriver_win64.zip",
    );
  });
});

describe("listsDesktopApp", () => {
  it("finds the app in `tasklist /fo csv /nh` output", () => {
    const output = '"keitora-desktop.exe","1234","Console","1","90,000 K"\r\n';
    expect(listsDesktopApp(output)).toBe(true);
  });

  it("ignores the message tasklist prints when nothing matches, in any language", () => {
    expect(
      listsDesktopApp(
        "INFO: No tasks are running which match the specified criteria.\r\n",
      ),
    ).toBe(false);
    expect(
      listsDesktopApp("INFORMACIÓN: no hay tareas ejecutándose.\r\n"),
    ).toBe(false);
  });
});

describe("listsServicePipe", () => {
  it("finds the service's pipe, whatever its case", () => {
    expect(listsServicePipe(["other", "Keitora"])).toBe(true);
  });

  it("ignores pipes that only contain its name", () => {
    expect(listsServicePipe(["keitora-dev", "mojo.keitora"])).toBe(false);
  });
});

describe("serviceEnv", () => {
  it("renames the browsers so that no real one is ended", () => {
    const env = serviceEnv({ PATH: "C:\\bin" }, 42);
    expect(env).toEqual({
      PATH: "C:\\bin",
      KEITORA_DEV_BROWSER_EXE_PREFIX: "zq-e2e-42-",
    });
  });

  it("drops every inherited development setting, in any case", () => {
    const env = serviceEnv(
      {
        KEITORA_DEV_BROWSER_EXE_PREFIX: "",
        KEITORA_DEV_BROWSER_GRACE_MS: "1",
        keitora_dev_extension_report_expiry_ms: "1",
        KEITORA_OTHER: "kept",
      },
      7,
    );
    expect(env).toEqual({
      KEITORA_OTHER: "kept",
      KEITORA_DEV_BROWSER_EXE_PREFIX: "zq-e2e-7-",
    });
  });
});
