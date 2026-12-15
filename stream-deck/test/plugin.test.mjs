import { test } from "node:test"
import assert from "node:assert/strict"
import { randomUUID } from "node:crypto"
import { spawn } from "node:child_process"
import { once } from "node:events"
import { mkdir, mkdtemp, copyFile, rm, writeFile } from "node:fs/promises"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createServer } from "node:net"
import { setTimeout as wait } from "node:timers/promises"
import { WebSocketServer } from "ws"
import { address, controlRoot } from "../src/agent.mjs"
import { choices, forDisplay, plan } from "../src/actions.mjs"

function fixture() {
  return {
    running: true,
    busy: "",
    channels: [
      {
        name: "My Mic",
        level: { gain: 1, mute: false },
        effects: { highPass: false, compressor: true },
        sends: [
          { mix: "Live", level: { gain: 0.75, mute: false } },
          { mix: "Local", level: null },
        ],
      },
    ],
    mixes: [
      { name: "Live", level: { gain: 1, mute: false } },
      { name: "Local", level: { gain: 0.3, mute: true } },
    ],
    pads: ["Bleep", "Reaction 🐈"],
    inputs: ["Private microphone"],
    outputs: ["Private output"],
  }
}
test("only picker names leave the mixer bridge", () => {
  assert.deepEqual(choices(fixture()), {
    channels: ["My Mic"],
    mixes: ["Live", "Local"],
    pads: ["Bleep", "Reaction 🐈"],
  })
  assert.deepEqual(plan("pad", { name: "Bleep" }, fixture()).order, { action: "pad", name: "Bleep" })
  assert.deepEqual(plan("stop", {}, fixture()).order, { action: "pad" })
  assert.deepEqual(plan("effect", { channel: "My Mic", effect: "high_pass" }, fixture()).order, {
    action: "effects",
    channel: "My Mic",
    high_pass: true,
  })
})
test("mixer levels, key steps and rotary bounds preserve independent sends", () => {
  const state = fixture()
  const level = (s, ...args) => plan("level", s, state, ...args).order
  assert.deepEqual(level({ channel: "My Mic" }), { action: "channel", channel: "My Mic", mute: true })
  assert.deepEqual(level({ mix: "Local", target: "mix", op: "up" }), {
    action: "mix",
    mix: "Local",
    gain: 0.35,
  })
  assert.deepEqual(level({ channel: "My Mic", mix: "Live", target: "route", op: "down", step: 7 }), {
    action: "route",
    channel: "My Mic",
    mix: "Live",
    gain: 0.68,
  })
  assert.equal(level({ channel: "My Mic" }, "rotate", 99).gain, 1.5)
  assert.equal(level({ channel: "My Mic" }, "rotate", -99).gain, 0)
  assert.equal(level({ channel: "My Mic", op: "set", percent: 0 }).gain, 0)
  assert.equal(level({ channel: "My Mic", op: "set", percent: 150 }).gain, 1.5)
  assert.equal(plan("route", { channel: "My Mic", mix: "Local" }, state).order.connected, true)
  assert.equal(plan("route", { channel: "My Mic", mix: "Live" }, state).order.connected, false)
  assert.equal(
    forDisplay("level", { channel: "My Mic", mix: "Local", target: "route" }, state, false).value,
    "Unlinked"
  )
  assert.equal(forDisplay("level", {}, null, false).value, "Offline")
})
test("missing, duplicate or invalid controls do not send unintended commands", () => {
  const f = fixture()
  for (const p of [
    { channel: "" },
    { channel: "Missing" },
    { channel: "My Mic", target: "output" },
    { channel: "My Mic", op: "set", percent: 151 },
    { channel: "My Mic", op: "set", percent: "NaN" },
    { channel: "My Mic", op: "up", step: -1 },
    { channel: "My Mic", target: "route", mix: "Local" },
  ]) {
    assert.throws(() => plan("level", p, f))
  }
  assert.throws(() => plan("pad", {}, f))
  f.pads.push("bleep")
  assert.throws(() => plan("pad", { name: "BLEEP" }, f), /Duplicate/)
  assert.throws(() => plan("effect", { channel: "My Mic", effect: "plugin_parameters" }, f))
  assert.throws(() => address("", "../wrong"))
  const id = "a".repeat(32)
  assert.equal(address("unused", id, "win32"), "\\\\.\\pipe\\hypewave-" + id)
  assert.equal(address("root", id, "darwin"), join("root", "a".repeat(12)))
  assert.equal(
    controlRoot("darwin", {}, "home"),
    join("home", "Library", "Application Support", "app.hypewave.mixer", "control")
  )
})

test(
  "actual bundled SDK, simulated host and isolated opt-in mixer socket",
  {
    timeout: 20000,
    skip: !["win32", "darwin"].includes(process.platform),
  },
  async (t) => {
    const home = await mkdtemp(join(tmpdir(), "hw-sd-"))
    const plugin = "app.hypewave.mixer.sdPlugin"
    const cwd = join(home, plugin)
    const env = { ...process.env, APPDATA: home, HOME: home, USERPROFILE: home }
    const root = controlRoot(process.platform, env, home)
    const endpoint = randomUUID().replaceAll("-", "")
    const received = [],
      edits = []
    const state = fixture()
    const server = createServer((socket) => {
      let line = ""
      socket.setEncoding("utf8")
      socket.on("error", () => {})
      socket.on("data", (data) => {
        line += data
        if (!line.endsWith("\n")) return
        const cmd = JSON.parse(line)
        if (cmd.action === "snapshot") return socket.end(JSON.stringify(state) + "\n")
        edits.push(cmd)
        if (cmd.action === "pad") {
          if (cmd.name === "Bleep") return socket.end() // Lost acknowledgement. Never replay.
          return socket.end('{"queued":true}\n')
        }
        if (cmd.action === "channel" || cmd.action === "route") {
          const level =
            cmd.action === "channel" ? state.channels[0].level : state.channels[0].sends[0].level
          if (cmd.gain !== undefined) level.gain = cmd.gain
          if (cmd.mute !== undefined) level.mute = cmd.mute
        }
        socket.end(JSON.stringify({ action: cmd.action, accepted: true }) + "\n")
      })
    })
    const sd = new WebSocketServer({ host: "127.0.0.1", port: 0 })
    let child,
      stderr = ""
    t.after(async () => {
      for (const peer of sd.clients) peer.terminate()
      sd.close()
      server.close()
      if (child?.exitCode === null) {
        const done = once(child, "exit")
        child.kill()
        await done
      }
      // Only this test's fresh temporary plugin directory and synthetic endpoint.
      await rm(home, { recursive: true, force: true, maxRetries: 3 })
    })
    await once(sd, "listening")
    await mkdir(root, { recursive: true })
    await mkdir(join(cwd, "bin"), { recursive: true })
    for (const file of ["manifest.json", "bin/plugin.js", "bin/package.json"]) {
      await copyFile(join(plugin, file), join(cwd, file))
    }
    await writeFile(join(root, "endpoint"), endpoint)
    server.listen(address(root, endpoint))
    await once(server, "listening")
    const info = {
      application: {
        language: "en",
        version: "7.6.1.23033",
        platform: process.platform === "win32" ? "windows" : "mac",
      },
      devices: [{ id: "fake", name: "Test Deck", type: 7, size: { columns: 4, rows: 2 } }],
      plugin: { uuid: "app.hypewave.mixer", version: "0.1.0.0" },
    }
    let peer
    sd.on("connection", (ws) => {
      peer = ws
      ws.on("message", (msg) => received.push(JSON.parse(msg)))
    })
    child = spawn(
      process.execPath,
      [
        "bin/plugin.js",
        "-port",
        String(sd.address().port),
        "-pluginUUID",
        "mock",
        "-registerEvent",
        "registerPlugin",
        "-info",
        JSON.stringify(info),
      ],
      { env, cwd, windowsHide: true, stdio: ["ignore", "ignore", "pipe"] }
    )
    child.stderr.on("data", (data) => {
      stderr += data
    })
    async function expect(fn) {
      for (let i = 0; i < 300; i++) {
        if (fn()) return
        if (child.exitCode !== null) break
        await wait(10)
      }
      assert.fail(
        "Missing " +
          fn +
          "; exit " +
          child.exitCode +
          "; " +
          stderr.slice(-500) +
          "; " +
          JSON.stringify(received.slice(-3))
      )
    }
    await expect(() => received.some((msg) => msg.event === "registerPlugin" && msg.uuid === "mock"))
    function send(event, context, kind, settings, extra = {}) {
      const controller = context === "dial" ? "Encoder" : "Keypad"
      peer.send(
        JSON.stringify({
          event,
          action: "app.hypewave.mixer." + kind,
          context,
          device: "fake",
          payload: {
            controller,
            settings,
            coordinates: { column: 0, row: 0 },
            isInMultiAction: false,
            ...extra,
          },
        })
      )
    }
    const channel = { target: "channel", channel: "My Mic" }
    const sendLevel = { target: "route", channel: "My Mic", mix: "Live", step: 5 }
    send("willAppear", "key", "level", channel)
    send("willAppear", "dial", "level", sendLevel)
    send("willAppear", "pad", "pad", { name: "Bleep" })
    await expect(() => received.some((m) => m.event === "setTitle" && m.payload.title.includes("100%")))
    await expect(() =>
      received.some(
        (m) => m.event === "setFeedback" && m.payload.value === "75%" && m.payload.title === "Liv·My Mic"
      )
    )
    send("propertyInspectorDidAppear", "key", "level", channel)
    send("sendToPlugin", "key", "level", channel, { type: "refresh" })
    await expect(() =>
      received.some((m) => m.event === "sendToPropertyInspector" && m.payload.pads?.length === 2)
    )
    send("keyDown", "key", "level", channel)
    await expect(() => received.some((m) => m.event === "setTitle" && m.payload.title.includes("Mute")))
    assert.deepEqual(edits[0], { action: "channel", channel: "My Mic", mute: true })
    send("dialRotate", "dial", "level", sendLevel, { ticks: 2 })
    send("dialRotate", "dial", "level", sendLevel, { ticks: -1 })
    await expect(() => state.channels[0].sends[0].level.gain === 0.8)
    send("dialDown", "dial", "level", sendLevel)
    await expect(() => state.channels[0].sends[0].level.mute)
    send("touchTap", "dial", "level", sendLevel)
    await expect(() => !state.channels[0].sends[0].level.mute)
    send("keyDown", "pad", "pad", { name: "Bleep" })
    await expect(() => received.some((m) => m.event === "showAlert" && m.context === "pad"))
    send("didReceiveSettings", "pad", "pad", { name: "Reaction 🐈" })
    send("keyDown", "pad", "pad", { name: "Reaction 🐈" })
    await expect(() => received.some((m) => m.event === "showOk" && m.context === "pad"))
    assert.deepEqual(
      edits.filter((o) => o.action === "pad").map((o) => o.name),
      ["Bleep", "Reaction 🐈"]
    )
    state.busy = "Importing"
    const before = edits.length
    send("keyDown", "key", "level", channel)
    await expect(() => received.some((m) => m.event === "showAlert" && m.context === "key"))
    assert.equal(edits.length, before)
    send("willDisappear", "key", "level", channel)
    send("willDisappear", "dial", "level", sendLevel)
    send("willDisappear", "pad", "pad", { name: "Reaction 🐈" })
  }
)
