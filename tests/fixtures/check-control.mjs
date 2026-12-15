// Usage: node tests/fixtures/check-control.mjs EXE [--isolated-edit]
// Default checks the built-in commands and handshake with local access OFF.
// The optional test changes only an isolated, device-free test profile.
import { spawn, spawnSync } from "node:child_process"
import { createInterface } from "node:readline"
import { resolve } from "node:path"
import assert from "node:assert/strict"

const exe = resolve(process.argv[2])
const edit = process.argv[3] === "--isolated-edit"
if (edit && !exe.replaceAll("\\", "/").toLowerCase().endsWith("/artifacts/bench/hypewave.exe"))
  throw Error("Use the isolated benchmark build")
function cli(input, expected = 0, stdin) {
  const result = spawnSync(exe, ["--control", input], {
    input: stdin,
    windowsHide: true,
    timeout: 18000,
    encoding: "utf8",
  })
  assert.equal(result.status, expected, result.stderr + result.stdout.slice(0, 110))
  return JSON.parse(result.stdout)
}
assert.equal(cli("help").example.action, "snapshot")
assert.match(cli("-", 1, '{"action":"snapshot","other":3}').error, /unknown field/i)
assert.match(
  cli("-", 1, '{"action":"route","channel":"Game","mix":"Live","extra":4}').error,
  /unknown field/i
)
assert.match(cli("-", 1, "x".repeat(16385)).error, /too large/i)
assert.match(cli('{"action":"unknown"}', 1).error, /unknown/i)
if (!edit) assert.match(cli("-", 1, '{"action":"snapshot"}').error, /enable Local agent control/)
const child = spawn(exe, ["--mcp"], { windowsHide: true, stdio: ["pipe", "pipe", "inherit"] })
const replies = createInterface({ input: child.stdout })[Symbol.asyncIterator]()
const limit = setTimeout(() => child.kill(), 45000)
let seq = 0
function send(payload) {
  child.stdin.write(JSON.stringify({ jsonrpc: "2.0", ...payload }) + "\n")
}
async function rpc(method, params = {}) {
  const id = ++seq
  send({ id, method, params })
  for (;;) {
    const next = await replies.next()
    assert.equal(next.done, false, "MCP process stopped without responding")
    const response = JSON.parse(next.value)
    if (response.id !== id) continue
    assert(!response.error, JSON.stringify(response.error))
    return response.result
  }
}
try {
  const init = await rpc("initialize", {
    protocolVersion: "2025-06-18",
    capabilities: {},
    clientInfo: { name: "HYPEWave smoke test", version: "1.0.0" },
  })
  assert(init.capabilities.tools)
  send({ method: "notifications/initialized" })
  const { tools } = await rpc("tools/list")
  assert.deepEqual(tools.map((t) => t.name).sort(), ["configure_mixer", "get_mixer"])
  assert.match(JSON.stringify(tools), /set_parameter/)
  assert.doesNotMatch(JSON.stringify(tools), /"transport"/)
  const snapshot = () => rpc("tools/call", { name: "get_mixer", arguments: {} })
  const invoke = (order) => rpc("tools/call", { name: "configure_mixer", arguments: { order } })
  const first = await snapshot()
  if (!edit) {
    assert.equal(first.isError, true)
    assert.match(first.content[0].text, /enable Local agent control/)
  } else {
    assert(!first.isError, first.content[0].text)
    const original = JSON.parse(first.content[0].text)
    assert(original.running && original.mixes.every((m) => m.outputs.length === 0))
    assert(original.channels.every((c) => !c.detected.length && c.sources.every((name) => name === "Soundboard")))
    const read = (m) =>
      m.channels.find((c) => c.name === "Game").sends.find((s) => s.mix === "Stream Mix").level
    const old = read(original)
    const command = { action: "route", channel: "Game", mix: "Stream Mix" }
    assert.equal((await invoke({ ...command, gain: 9 })).isError, true)
    try {
      const result = await invoke({ ...command, gain: 0.31, mute: !old.mute })
      assert.equal(JSON.parse(result.content[0].text).accepted, true)
      assert.deepEqual(read(cli('{"action":"snapshot"}')), { gain: 0.31, mute: !old.mute })
    } finally {
      cli(JSON.stringify({ ...command, ...old }))
    }
    assert.deepEqual(read(JSON.parse((await snapshot()).content[0].text)), old)
  }
  console.log(
    "CLI help, invalid arguments, MCP handshake, tool discovery and " +
      (edit ? "live edit, readback and restore" : "disabled access") +
      " passed"
  )
} finally {
  child.stdin.end()
  child.once("exit", () => clearTimeout(limit))
  limit.unref()
}
