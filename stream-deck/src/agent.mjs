// Same per-user endpoint and single-line protocol as --control, without a child
// process for each dial tick. No executable path, server or credentials to set up.
import { readFile } from "node:fs/promises"
import { connect } from "node:net"
import { homedir } from "node:os"
import { join } from "node:path"

export function controlRoot(platform = process.platform, env = process.env, home = homedir()) {
  const config = platform === "win32" ? env.APPDATA : join(home, "Library", "Application Support")
  if (!config || !["win32", "darwin"].includes(platform)) throw Error("Unsupported platform")
  return join(config, "app.hypewave.mixer", "control")
}

export function address(root, id, platform = process.platform) {
  if (!/^[a-f0-9]{32}$/i.test(id)) throw Error("Unavailable")
  return platform === "win32" ? "\\\\.\\pipe\\hypewave-" + id : join(root, id.slice(0, 12))
}

export async function request(order, root = controlRoot()) {
  const file = join(root, "endpoint")
  const path = address(root, await readFile(file, "utf8"))
  const body = JSON.stringify(order) + "\n"
  if (Buffer.byteLength(body) > 16384) throw Error("Command too long")
  return new Promise((resolve, reject) => {
    const socket = connect(path)
    const timer = setTimeout(() => finish(Error("No reply")), 12000)
    const parts = []
    let size = 0
    function finish(error, value) {
      clearTimeout(timer)
      socket.destroy()
      if (error) reject(error)
      else resolve(value)
    }
    socket.once("error", finish)
    socket.once("end", () => finish(Error("Incomplete reply")))
    socket.once("connect", () => socket.write(body))
    socket.on("data", (part) => {
      size += part.length
      if (size > 1024 * 1024) return finish(Error("Reply too large"))
      parts.push(part)
      if (!part.includes(10)) return
      try {
        const response = JSON.parse(Buffer.concat(parts).toString("utf8"))
        finish(null, response)
      } catch (error) {
        finish(error)
      }
    })
  })
}
