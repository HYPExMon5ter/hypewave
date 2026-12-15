import { test } from "node:test"
import assert from "node:assert/strict"
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { prepare, releaseAsset, validateTag } from "../scripts/prepare-release.mjs"

test("publish only the exact stable version built by Cargo", () => {
  validateTag("v0.10.1", "0.10.1")
  for (const tag of ["v0.10.2", "0.10.1", "v0.10.1-rc.1", "v0.10.1+dev", "v0.10.01", "v0.10.1/extra"])
    assert.throws(() => validateTag(tag, "0.10.1"))
  assert.throws(() => validateTag("v1.0.0-beta", "1.0.0-beta"))
})

test("asset names match the native updater", () => {
  assert.equal(releaseAsset("win32", "x64"), "HYPEWave-windows-x86_64.exe")
  assert.equal(releaseAsset("linux", "x64"), "HYPEWave-linux-x86_64")
  assert.equal(releaseAsset("darwin", "arm64"), "HYPEWave-macos-aarch64.zip")
  assert.equal(releaseAsset("darwin", "x64"), "HYPEWave-macos-x86_64.zip")
  assert.throws(() => releaseAsset("win32", "ia32"))
})

test("prepare exact standalone binaries and reject empty files", (t) => {
  const src = mkdtempSync(join(tmpdir(), "hypewave-release-"))
  t.after(() => rmSync(src, { recursive: true, force: true }))
  const dest = join(src, "release")
  for (const [platform, name] of [
    ["win32", "hypewave.exe"],
    ["linux", "hypewave"],
  ]) {
    writeFileSync(join(src, name), platform)
    assert.equal(readFileSync(prepare(src, dest, platform, "x64"), "utf8"), platform)
  }
  writeFileSync(join(src, "hypewave"), "")
  assert.throws(() => prepare(src, dest, "linux", "x64"))
})
