// The GPUI client reads a single build-time HTTPS origin.
import { spawnSync } from "node:child_process"
const [origin, ...args] = process.argv.slice(2)
if (!origin || !/^https:\/\/[a-z0-9.-]+$/.test(origin) || new URL(origin).origin !== origin) {
  throw Error("Supply one HTTPS origin without a path or trailing slash.")
}
if (args.some((arg) => arg !== "--no-bundle")) throw Error("Unexpected build option.")
const child = spawnSync(
  "cargo",
  ["build", "--locked", "--release", "--manifest-path", "src-tauri/Cargo.toml", "--bin", "hypewave"],
  {
    stdio: "inherit",
    env: { ...process.env, HYPEWAVE_USAGE_ORIGIN: origin },
  }
)
if (child.error) throw child.error
process.exitCode = child.status ?? 1
