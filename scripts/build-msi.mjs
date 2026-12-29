// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Builds Keitora's MSI from the release programs. Run it through its recipe, which builds
// those first:
//
//     just msi
//
// It needs the .NET SDK, in the version of installer/global.json, for WiX, whose version
// installer/.config/dotnet-tools.json pins, and whose signer installer/nuget.config does. It
// also needs the extension's id in each store, in KEITORA_CHROME_EXTENSION_ID and
// KEITORA_EDGE_EXTENSION_ID. The native messaging manifests allow those two extensions and
// nothing else.
//
// With `--check` it only checks the environment, which the recipe does before it builds
// anything. Exit codes: 0 when done, 1 when something is wrong, which it says.
//
// It writes target/msi/keitora-<version>-x64.msi, and what it is made from in
// target/msi/build. WiX's validation (ICE) is part of the build.

import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const REPOSITORY_ROOT = fileURLToPath(new URL("..", import.meta.url));
const INSTALLER = join(REPOSITORY_ROOT, "installer");

/** Each native messaging manifest, and the variable with the id of its store's extension. */
const MANIFESTS = [
  { file: "chrome.json", variable: "KEITORA_CHROME_EXTENSION_ID" },
  { file: "edge.json", variable: "KEITORA_EDGE_EXTENSION_ID" },
];

/** What stands for the id in the templates of installer/nmh. */
const PLACEHOLDER = "__EXTENSION_ID__";

/**
 * Variables that would change what Cargo builds or where: the first two replace the static C
 * runtime of .cargo/config.toml (#300), and the third moves the programs, so that this would
 * package old ones.
 */
const FORBIDDEN_VARIABLES = ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET"];

/**
 * ICE checks that don't apply:
 * - ICE43 and ICE57 want a shortcut's component to belong to one user. This Start menu is
 *   every user's, since the MSI only installs for the computer.
 * - ICE61 warns that an equal version is replaced, which is on purpose (ADR-0035).
 */
const SUPPRESSED_ICES = ["ICE43", "ICE57", "ICE61"];

/** What is wrong with the environment `env`, one message each. */
export function environmentProblems(env) {
  const problems = [];
  for (const { variable } of MANIFESTS) {
    const id = env[variable];
    if (!id) {
      problems.push(`${variable} isn't set: it is the extension's id in that store.`);
    } else if (!/^[a-p]{32}$/.test(id)) {
      problems.push(
        `${variable} isn't an extension id (32 letters from a to p): ${JSON.stringify(id)}.`,
      );
    }
  }
  for (const variable of FORBIDDEN_VARIABLES) {
    if (env[variable]) {
      problems.push(`${variable} is set, which would change the programs. Unset it.`);
    }
  }
  return problems;
}

/**
 * The MSI's version for `version`: its three numbers. Windows Installer knows no
 * pre-release suffixes. Throws if Windows Installer can't hold them.
 */
export function msiVersion(version) {
  const numbers = /^(\d+)\.(\d+)\.(\d+)(?:[-+].*)?$/.exec(version)?.slice(1).map(Number);
  if (!numbers || numbers[0] > 255 || numbers[1] > 255 || numbers[2] > 65535) {
    throw new Error(`${JSON.stringify(version)} can't be an MSI's version.`);
  }
  return numbers.join(".");
}

/** The manifest `template` with the extension's `id`. */
export function fillManifest(template, id) {
  const parts = template.split(PLACEHOLDER);
  if (parts.length !== 2) {
    throw new Error(`A manifest template must hold ${PLACEHOLDER} exactly once.`);
  }
  return parts.join(id);
}

/**
 * Throws unless the program `exe`, the bytes of a PE file, has the GUI subsystem (2). The MSI
 * runs the service program as SYSTEM, which must never open a console window on the user's
 * desktop (ADR-0035).
 */
export function requireGuiSubsystem(exe) {
  const header = exe.readUInt32LE(0x3c);
  if (exe.toString("latin1", header, header + 4) !== "PE\0\0") {
    throw new Error("The service program isn't a PE file.");
  }
  // The signature and the file header take 24 bytes; Subsystem is at 68 in the optional header.
  const subsystem = exe.readUInt16LE(header + 24 + 68);
  if (subsystem !== 2) {
    throw new Error(`The service program must have the GUI subsystem (2), not ${subsystem}.`);
  }
}

/**
 * Runs a program with its output shown, or returned with `capture`; throws if it fails. `env`
 * is added to this process's environment.
 */
function run(program, args, { cwd = REPOSITORY_ROOT, capture = false, env = {} } = {}) {
  const result = spawnSync(program, args, {
    cwd,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    stdio: ["ignore", capture ? "pipe" : "inherit", "inherit"],
    env: { ...process.env, DOTNET_CLI_TELEMETRY_OPTOUT: "1", DOTNET_NOLOGO: "1", ...env },
  });
  if (result.error) {
    throw new Error(`Couldn't run ${program}: ${result.error.message}`);
  }
  if (result.status !== 0) {
    if (capture) {
      console.error(result.stdout);
    }
    throw new Error(`\`${program} ${args.join(" ")}\` failed (exit code ${result.status}).`);
  }
  return result.stdout;
}

/**
 * Downloads WiX into `work` and returns the options to run it with. Throws unless its package
 * has the signature that installer/nuget.config asks for.
 *
 * The folders are new and empty, so what runs was unpacked just now from the package that is
 * checked, and not by an earlier restore: dotnet keeps the unpacked files in one, and where it
 * found each tool in the other. `dotnet tool restore` checks the signature by itself only if the
 * source says that it signs all its packages, as nuget.org does.
 */
function restoreWix(work) {
  const packages = join(work, "nuget");
  const options = {
    cwd: INSTALLER, // Where dotnet finds the tool manifest, nuget.config and global.json
    env: {
      NUGET_PACKAGES: packages,
      DOTNET_CLI_HOME: join(work, "dotnet"),
      // dotnet does these two the first time it uses a CLI home. They would outlive the build.
      DOTNET_ADD_GLOBAL_TOOLS_TO_PATH: "false",
      DOTNET_GENERATE_ASPNET_CERTIFICATE: "false",
    },
  };
  run("dotnet", ["tool", "restore"], options); // Only unpacks it: nothing of WiX runs yet

  const manifest = readFileSync(join(INSTALLER, ".config", "dotnet-tools.json"), "utf8");
  const { version } = JSON.parse(manifest).tools.wix;
  const nupkg = join(packages, "wix", version, `wix.${version}.nupkg`);
  const verified = run("dotnet", ["nuget", "verify", "--all", nupkg], { ...options, capture: true });
  // It also exits with 0 for a file that isn't a package, so the certificate must be there.
  const config = readFileSync(join(INSTALLER, "nuget.config"), "utf8");
  const fingerprint = /fingerprint="([0-9a-f]{64})"/.exec(config)?.[1];
  if (!fingerprint || !verified.toLowerCase().includes(fingerprint)) {
    throw new Error("The WiX package isn't signed with the certificate of installer/nuget.config.");
  }
  return options;
}

/** Builds the MSI and returns its path. */
function build() {
  const metadata = JSON.parse(
    run("cargo", ["metadata", "--locked", "--no-deps", "--format-version", "1"], {
      capture: true,
    }),
  );
  const { version } = metadata.packages.find(({ name }) => name === "keitora-service");
  const programs = join(metadata.target_directory, "release");

  const output = join(REPOSITORY_ROOT, "target", "msi");
  const work = join(output, "build");
  // Nothing from an earlier build can end up in this one, nor pass for it if it fails.
  rmSync(output, { recursive: true, force: true });
  requireGuiSubsystem(readFileSync(join(programs, "keitora-service.exe")));
  mkdirSync(work, { recursive: true });
  for (const { file, variable } of MANIFESTS) {
    const template = readFileSync(join(INSTALLER, "nmh", file), "utf8");
    writeFileSync(join(work, file), fillManifest(template, process.env[variable]));
  }

  const wix = restoreWix(work);
  const msi = join(output, `keitora-${version}-x64.msi`);
  const variables = {
    Version: msiVersion(version),
    Root: REPOSITORY_ROOT.replace(/\\$/, ""),
    Programs: programs,
    Manifests: work,
  };
  run(
    "dotnet",
    [
      ...["tool", "run", "wix", "--", "build", "keitora.wxs"],
      ...["-arch", "x64", "-loc", "messages.wxl", "-culture", "en-US"],
      ...Object.entries(variables).flatMap(([name, value]) => ["-d", `${name}=${value}`]),
      ...["-intermediatefolder", join(work, "obj"), "-pdbtype", "none", "-o", msi],
    ],
    wix,
  );
  try {
    run(
      "dotnet",
      [
        ...["tool", "run", "wix", "--", "msi", "validate", msi, "-wx"],
        ...SUPPRESSED_ICES.flatMap((ice) => ["-sice", ice]),
        ...["-intermediatefolder", join(work, "obj")],
      ],
      wix,
    );
  } catch (error) {
    rmSync(msi, { force: true });
    throw error;
  }
  return msi;
}

function main() {
  // As in the justfile: only programs on PATH run, never one in the current directory.
  process.env.NoDefaultCurrentDirectoryInExePath = "1";
  const problems = environmentProblems(process.env);
  if (problems.length > 0) {
    console.error(["Can't build the MSI:", ...problems].join("\n  "));
    return 1;
  }
  if (process.argv.includes("--check")) {
    return 0;
  }
  try {
    console.log(`Built ${build()}`);
    return 0;
  } catch (error) {
    console.error(error.message);
    return 1;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  process.exitCode = main();
}
