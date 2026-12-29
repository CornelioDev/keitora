// SPDX-License-Identifier: MIT OR Apache-2.0

// Acceptance tests for T-6.11: the beta's extension is loaded unpacked from a
// zip, with a fixed id that the MSI's native messaging manifests allow. Test
// depth: critical for that id, standard for the rest. They run in Node.js, on
// a copy of the files that packaging uses (support/t6-11-package.ts).
//
//  - AC-1 the committed key and id
//      the_committed_id_is_the_one_a_browser_derives_from_the_key
//      the_committed_key_is_an_rsa_public_key_of_at_least_2048_bits
//      no_tracked_file_holds_a_private_key_or_repeats_the_key
//  - AC-2 the package's contents
//      the_package_holds_exactly_the_build_with_the_key_in_its_manifest
//      the_package_is_named_after_the_version_with_its_beta_number
//  - AC-3 the same bytes from the same build
//      packaging_the_same_build_again_gives_the_same_bytes
//  - AC-4 failures say why and leave no zip, not even an earlier one
//      packaging_fails_without_a_build
//      packaging_fails_if_the_key_and_the_id_do_not_match
//      packaging_fails_if_the_build_has_a_key_already
//      packaging_fails_if_the_build_is_of_another_version
//  - AC-5 the MSI allows only the beta's id
//      just_beta_gives_the_msi_the_id_of_the_extension_it_packages
//    The MSI itself: crates/keitora-service/tests/acceptance_t6_11_msi.rs.
//
// AC-6 (the service force-installs nothing) is already covered by T-5.1's
// no_ids_write_no_forcelist_and_the_release_ids_are_absent, and the source
// manifest without a `key` by src/manifest.spec.ts.

import { execFileSync } from "node:child_process";
import { createPublicKey } from "node:crypto";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  utimesSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { build } from "vite";
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";

import {
  committedBetaKey,
  filesOf,
  idOfKey,
  readZip,
  REPOSITORY,
  RepositoryCopy,
  TOP,
} from "./support/t6-11-package";

type Manifest = Record<string, unknown>;

function parse(json: Buffer | undefined): Manifest {
  return JSON.parse(json?.toString("utf-8") ?? "null") as Manifest;
}

function publicKey() {
  const der = Buffer.from(committedBetaKey().key, "base64");
  return createPublicKey({ key: der, format: "der", type: "spki" });
}

describe("the beta's key", () => {
  it("the_committed_id_is_the_one_a_browser_derives_from_the_key", () => {
    const { key, id } = committedBetaKey();

    expect(id).toMatch(/^[a-p]{32}$/);
    expect(id).toBe(idOfKey(key));
  });

  it("the_committed_key_is_an_rsa_public_key_of_at_least_2048_bits", () => {
    const { key } = committedBetaKey();
    const parsed = publicKey();

    expect(parsed.asymmetricKeyType).toBe("rsa");
    expect(parsed.asymmetricKeyDetails?.modulusLength).toBeGreaterThanOrEqual(
      2048,
    );
    // Nothing else in it: no line breaks, no other encoding, no extra bytes.
    const exported = parsed.export({ format: "der", type: "spki" });
    expect(key).toBe(exported.toString("base64"));
  });

  it("no_tracked_file_holds_a_private_key_or_repeats_the_key", () => {
    expect(Object.keys(committedBetaKey()).sort()).toEqual(["id", "key"]);
    const modulus = Buffer.from(
      publicKey().export({ format: "jwk" }).n ?? "",
      "base64url",
    );
    expect(modulus.length).toBeGreaterThanOrEqual(256);
    // Every form of an RSA private key holds the modulus. In Base64 it looks
    // different depending on where its bytes fall in the groups of three.
    const encoded = [0, 1, 2].map((offset) =>
      modulus.subarray(offset, offset + 240).toString("base64"),
    );
    const tracked = execFileSync("git", ["ls-files", "-z"], {
      cwd: REPOSITORY,
      encoding: "utf8",
    })
      .split("\0")
      .filter((path) => path !== "" && existsSync(join(REPOSITORY, path)));
    expect(tracked).toContain("extension/beta-key.json");

    const pem = /-----BEGIN [A-Z ]*PRIVATE KEY-----/;
    const suspicious = tracked.filter((path) => {
      const bytes = readFileSync(join(REPOSITORY, path));
      const text = bytes.toString("latin1");
      const base64 = text
        .replace(/\s|\\[rn]/g, "")
        .replaceAll("-", "+")
        .replaceAll("_", "/");
      const holdsModulus =
        bytes.includes(modulus) ||
        text.toLowerCase().includes(modulus.toString("hex")) ||
        encoded.some((part) => base64.includes(part));
      return (
        pem.test(text) ||
        /\.(pem|key|pfx|p12|pvk|crx)$/i.test(path) ||
        (holdsModulus && path !== "extension/beta-key.json")
      );
    });
    expect(suspicious).toEqual([]);
  });
});

describe("the package", () => {
  let built: string;
  const copies: RepositoryCopy[] = [];

  beforeAll(async () => {
    built = mkdtempSync(join(tmpdir(), "keitora-t6-11-build-"));
    await build({
      root: join(REPOSITORY, "extension"),
      logLevel: "silent",
      build: { outDir: built, emptyOutDir: true },
    });
  }, 120_000);

  afterEach(() => {
    for (const copy of copies.splice(0)) {
      copy.remove();
    }
  });

  afterAll(() => {
    rmSync(built, { recursive: true, force: true });
  });

  function repositoryCopy(): RepositoryCopy {
    const copy = new RepositoryCopy(built);
    copies.push(copy);
    return copy;
  }

  /** A copy that was packaged once, so its zip is in `target/extension`. */
  function packaged(): RepositoryCopy {
    const copy = repositoryCopy();
    const { status, output } = copy.package();
    expect(status, output).toBe(0);
    expect(copy.packages()).toHaveLength(1);
    return copy;
  }

  it("the_package_holds_exactly_the_build_with_the_key_in_its_manifest", () => {
    const { key, id } = committedBetaKey();
    const copy = packaged();
    const { version } = parse(
      readFileSync(join(REPOSITORY, "extension", "package.json")),
    );
    const dist = filesOf(built);

    expect(copy.packages()).toEqual([
      `keitora-extension-${String(version)}.zip`,
    ]);
    const files = readZip(copy.zip()).filter(
      // An entry for a folder is fine if one of the files is in it.
      ([name]) =>
        !name.endsWith("/") ||
        ![...dist.keys()].some((path) => `${TOP}${path}`.startsWith(name)),
    );
    // The exact list leaves no room for `..`, `\`, or a path outside the folder.
    expect(files.map(([name]) => name).sort()).toEqual(
      [...dist.keys()].map((path) => `${TOP}${path}`).sort(),
    );
    for (const [name, data] of files) {
      expect(name).not.toMatch(/\.map$|\.spec\.|\.test\.|(^|\/)tests?\//);
      if (name !== `${TOP}manifest.json`) {
        const same = dist.get(name.slice(TOP.length))?.equals(data);
        expect(same, name).toBe(true);
      }
    }

    const manifest = parse(
      files.find(([name]) => name === `${TOP}manifest.json`)?.[1],
    );
    const builtManifest = parse(dist.get("manifest.json"));
    expect(builtManifest).not.toHaveProperty("key");
    expect(manifest).toEqual({ ...builtManifest, key });
    expect(idOfKey(String(manifest.key))).toBe(id);
    // The build itself stays as it was, for the stores.
    expect(filesOf(copy.dist)).toEqual(dist);
  });

  it("the_package_is_named_after_the_version_with_its_beta_number", () => {
    const copy = repositoryCopy();
    copy.edit("package.json", { version: "0.1.0-beta.1" });
    copy.edit("dist/manifest.json", { version: "0.1.0.1" });

    const { status, output } = copy.package();

    expect(status, output).toBe(0);
    expect(copy.packages()).toEqual(["keitora-extension-0.1.0-beta.1.zip"]);
  });

  it("packaging_the_same_build_again_gives_the_same_bytes", () => {
    const copy = packaged();
    const first = copy.zip();

    // Another day, in another time zone: zips hold local times.
    for (const path of filesOf(copy.dist).keys()) {
      const day = new Date("2027-03-04T05:06:08Z");
      utimesSync(join(copy.dist, path), day, day);
    }
    const { status, output } = copy.package({ TZ: "Asia/Tokyo" });

    expect(status, output).toBe(0);
    expect(copy.zip().equals(first)).toBe(true);
    // And in another folder.
    const other = repositoryCopy();
    const again = other.package({ TZ: "America/New_York" });
    expect(again.status, again.output).toBe(0);
    expect(other.zip().equals(first)).toBe(true);
  });

  /** Packages a broken copy again, and returns what it says about it. */
  function failure(copy: RepositoryCopy): string {
    const { status, output } = copy.package();
    expect(status, output).toBe(1);
    // A message, not an exception nobody caught.
    expect(output).not.toMatch(/^\s+at .+:\d+:\d+\)?$/m);
    expect(copy.packages()).toEqual([]);
    return output;
  }

  it("packaging_fails_without_a_build", () => {
    const copy = packaged();
    rmSync(copy.dist, { recursive: true });

    expect(failure(copy)).toMatch(/extension[\\/]dist/);
  });

  it("packaging_fails_if_the_key_and_the_id_do_not_match", () => {
    const { id } = committedBetaKey();
    const copy = packaged();
    // Still a valid id, but another extension's.
    const other = (id.startsWith("a") ? "b" : "a") + id.slice(1);
    copy.edit("beta-key.json", { id: other });

    const message = failure(copy);

    expect(message).toContain("beta-key.json");
    expect(message).toContain(other);
  });

  it("packaging_fails_if_the_build_has_a_key_already", () => {
    const copy = packaged();
    // Even the right one: the build is also what the stores get.
    copy.edit("dist/manifest.json", { key: committedBetaKey().key });

    const message = failure(copy);

    expect(message).toContain("manifest.json");
    expect(message).toMatch(/\bkey\b/);
  });

  it("packaging_fails_if_the_build_is_of_another_version", () => {
    const copy = repositoryCopy();
    copy.edit("package.json", { version: "0.1.0-beta.1" });
    copy.edit("dist/manifest.json", { version: "0.1.0.1" });
    const { status, output } = copy.package();
    expect(status, output).toBe(0);
    copy.edit("package.json", { version: "0.1.0-beta.2" });

    const message = failure(copy);

    expect(message).toContain("0.1.0.1");
    expect(message).toContain("0.1.0-beta.2");
  });

  it("just_beta_gives_the_msi_the_id_of_the_extension_it_packages", () => {
    const copy = repositoryCopy();

    // The caller has other ids set, as for `just msi`.
    const { status, output, msi } = copy.justBeta({
      KEITORA_CHROME_EXTENSION_ID: "a".repeat(32),
      KEITORA_EDGE_EXTENSION_ID: "b".repeat(32),
    });

    expect(status, output).toBe(0);
    const { id } = committedBetaKey();
    const builds = msi.filter(({ args }) => !args.includes("--check"));
    expect(builds, output).toHaveLength(1);
    for (const { chrome, edge } of msi) {
      expect({ chrome, edge }).toEqual({ chrome: id, edge: id });
    }
    const manifest = readZip(copy.zip()).find(
      ([name]) => name === `${TOP}manifest.json`,
    );
    expect(idOfKey(String(parse(manifest?.[1]).key))).toBe(id);
  }, 90_000);
});
