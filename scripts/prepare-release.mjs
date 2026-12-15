// Build outputs already tested by the desktop matrix. No credentials or network required.
import { execFileSync } from "node:child_process"
import { copyFileSync, mkdirSync, statSync } from "node:fs"
import { join, resolve } from "node:path"

export function releaseAsset(platform, arch) {
  const os = { win32: "windows", darwin: "macos", linux: "linux" }[platform]
  const cpu = { x64: "x86_64", arm64: "aarch64" }[arch]
  if (!os || !cpu) throw Error("Unsupported release platform or architecture")
  const ext = os === "windows" ? ".exe" : os === "macos" ? ".zip" : ""
  return `HYPEWave-${os}-${cpu}${ext}`
}

export function validateTag(tag, version) {
  if (!/^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(tag) || tag !== "v" + version)
    throw Error("The release tag must match the stable Cargo version v" + version)
}

export function prepare(folder, output, platform, arch) {
  const asset = join(output, releaseAsset(platform, arch))
  mkdirSync(output, { recursive: true })
  if (platform === "darwin") {
    // Exact paths consumed by the bundle installer. Preserve the code signature.
    execFileSync("/usr/bin/codesign", ["--verify", "--strict", "HYPEWave.app"], { cwd: folder })
    execFileSync(
      "/usr/bin/zip",
      [
        "-q",
        "-X",
        resolve(asset),
        "HYPEWave.app/Contents/Info.plist",
        "HYPEWave.app/Contents/MacOS/HYPEWave",
        "HYPEWave.app/Contents/Resources/HYPEWave.icns",
        "HYPEWave.app/Contents/_CodeSignature/CodeResources",
      ],
      { cwd: folder }
    )
  } else {
    copyFileSync(join(folder, platform === "win32" ? "hypewave.exe" : "hypewave"), asset)
  }
  const bytes = statSync(asset).size
  if (bytes < 1 || bytes > 160 * 1024 ** 2) throw Error("Release file is missing or too large")
  return asset
}

if (import.meta.main) {
  const metadata = JSON.parse(
    execFileSync(
      "cargo",
      [
        "metadata",
        "--no-deps",
        "--locked",
        "--format-version=1",
        "--manifest-path",
        "src-tauri/Cargo.toml",
      ],
      { encoding: "utf8" }
    )
  )
  const { version } = metadata.packages.find((p) => p.name === "hypewave")
  // CI checks the tag first, so a mistake doesn't surface after a full build.
  const args = process.argv.slice(2)
  const checkOnly = args[0] === "--check"
  const tag = args[checkOnly ? 1 : 0] ?? process.env.GITHUB_REF_NAME
  validateTag(tag, version)
  if (checkOnly) {
    console.log("Release tag matches", version)
  } else {
    const file = prepare(
      join(metadata.target_directory, "release"),
      resolve("artifacts/release", tag),
      process.platform,
      process.arch
    )
    console.log("Prepared", file)
  }
}
