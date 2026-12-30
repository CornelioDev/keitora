// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Tests for build-sounds.mjs: that the committed alarms are the ones it makes, and that they
// start and end in silence. `just check` runs them (`just test-scripts`).

import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";

import { SOUNDS_FOLDER, soundFiles } from "./build-sounds.mjs";

test("the committed sounds are the ones the script makes", () => {
  const files = soundFiles();
  assert.deepEqual(readdirSync(SOUNDS_FOLDER).sort(), files.map(([name]) => name).sort());
  for (const [name, content] of files) {
    // Not `deepEqual`, which would print every byte.
    assert.ok(
      content.equals(readFileSync(join(SOUNDS_FOLDER, name))),
      `${name} is out of date: run \`just sounds\` and commit it`,
    );
  }
});

test("every sound starts and ends in silence, so it doesn't click", () => {
  for (const [name, content] of soundFiles()) {
    assert.equal(content.readInt16LE(44), 0, `the start of ${name}`);
    assert.equal(content.readInt16LE(content.length - 2), 0, `the end of ${name}`);
  }
});
