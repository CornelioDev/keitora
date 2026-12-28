// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Tests for build-msi.mjs, with Node's own test runner: what it decides before WiX runs.
// The MSI itself is tested in crates/keitora-service/tests/acceptance_t6_1_msi.rs.
//
// `just check` runs them (`just test-scripts`).

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import {
  environmentProblems,
  fillManifest,
  msiVersion,
  requireGuiSubsystem,
} from "./build-msi.mjs";

const ID = "abcdefghijklmnopabcdefghijklmnop";
const VALID = { KEITORA_CHROME_EXTENSION_ID: ID, KEITORA_EDGE_EXTENSION_ID: ID };

test("two valid ids are enough", () => {
  assert.deepEqual(environmentProblems(VALID), []);
});

test("each missing or invalid id is reported by its variable's name", () => {
  const invalid = [undefined, "", "__EXTENSION_ID__", ID.slice(1), `${ID}a`, `${ID}\n`, ID.toUpperCase()];
  for (const variable of Object.keys(VALID)) {
    for (const id of invalid) {
      const problems = environmentProblems({ ...VALID, [variable]: id });
      assert.equal(problems.length, 1, `${variable} = ${JSON.stringify(id)}`);
      assert.ok(problems[0].startsWith(variable));
    }
  }
  assert.equal(environmentProblems({}).length, 2);
});

test("a variable that would change the programs is refused", () => {
  for (const variable of ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET"]) {
    const [problem] = environmentProblems({ ...VALID, [variable]: "x" });
    assert.ok(problem.startsWith(variable));
  }
});

test("the MSI's version drops a pre-release suffix", () => {
  assert.equal(msiVersion("0.0.0"), "0.0.0");
  assert.equal(msiVersion("0.1.0-beta.1"), "0.1.0");
  assert.equal(msiVersion("1.2.65535+build"), "1.2.65535");
  for (const version of ["", "1.2", "1.2.3.4", "256.0.0", "0.256.0", "0.0.65536", "v1.2.3"]) {
    assert.throws(() => msiVersion(version), undefined, version);
  }
});

test("only a program with the GUI subsystem is packaged as the service", () => {
  const program = (subsystem, signature = "PE\0\0") => {
    const exe = Buffer.alloc(0x200);
    exe.writeUInt32LE(0x80, 0x3c);
    exe.write(signature, 0x80, "latin1");
    exe.writeUInt16LE(subsystem, 0x80 + 24 + 68);
    return exe;
  };
  requireGuiSubsystem(program(2));
  assert.throws(() => requireGuiSubsystem(program(3)), /not 3/);
  assert.throws(() => requireGuiSubsystem(program(2, "MZ")), /isn't a PE file/);
});

test("the templates of installer/nmh hold the id once, and filling them leaves JSON", () => {
  for (const file of ["chrome.json", "edge.json"]) {
    const template = readFileSync(new URL(`../installer/nmh/${file}`, import.meta.url), "utf8");
    assert.deepEqual(JSON.parse(fillManifest(template, ID)).allowed_origins, [
      `chrome-extension://${ID}/`,
    ]);
  }
  assert.throws(() => fillManifest("no placeholder", ID));
  assert.throws(() => fillManifest("__EXTENSION_ID__ __EXTENSION_ID__", ID));
});
