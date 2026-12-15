import { test, expect, type Page } from "@playwright/test"
import { resolve } from "node:path"

const setup = async (page: Page, fresh = false, wave = false, missingUsbip = false) => {
  const errors: string[] = []
  page.on("pageerror", (e) => errors.push(e.message))
  await page.route("http://hypewave.test/**", async (route) => {
    const path = new URL(route.request().url()).pathname
    await route.fulfill({ path: resolve("dist", "." + (path === "/" ? "/index.html" : path)) })
  })
  await page.addInitScript(
    ({ fresh, wave, missingUsbip }) => {
      const root = window as any
      if (!fresh) localStorage.setItem("hypewave.setup.v1", "seen")
      root.isTauri = true
      root.cableStatus = sessionStorage.getItem("usbip")
        ? { supported: true, count: 0, message: "USBip available." }
        : missingUsbip
          ? {
              supported: false,
              count: 0,
              message:
                "Install usbip-win2 to create HYPEWave cables for OBS, Discord and other apps. Your existing devices work without it.",
              installer: { version: "0.9.8.1", architecture: "x64", bytes: 26083632 },
            }
          : { supported: false, count: 0, message: "No transport" }
      root.calls = []
      root.apps = [
        { id: "app:2:22:chrome", name: "Chrome" },
        { id: "app:6:66:hero", name: "Hero", game: true },
        { id: "app:7:77:player", name: "Player" },
      ]
      root.__TAURI_INTERNALS__ = {
        metadata: { currentWindow: { label: "main" } },
        transformCallback: () => 42,
        invoke: async (command: string, args: any = {}) => {
          root.calls.push([command, JSON.parse(JSON.stringify(args))])
          switch (command) {
            case "agent_access":
              root.bridge = args.enabled ? args.channel : null
              return
            case "agent_reply":
              root.reply = args.result
              return
            case "plugin_parameters":
              return [
                { id: 14, name: "Gain", default: 1, unit: "", steps: 0, readOnly: false },
                { id: 15, name: "Status", readOnly: true },
              ]
            case "wave_available":
              return wave
            case "load_board":
              return []
            case "preview_file":
              return root.documentToImport
            case "export_file":
              return true
            case "finish_file":
              return [
                ...(args.action === "append" && root.existingPad ? [root.existingPad] : []),
                ...(root.documentToImport?.pads || []),
              ]
            case "plugin:window|is_decorated":
              return false
            case "devices":
              return {
                inputs: [{ id: "mic1", name: "USB Microphone", default: true }],
                apps: root.apps,
                outputs: [
                  { id: "a", name: "Headphones" },
                  { id: "b", name: "Games Cable" },
                ].filter((d) => d.id !== sessionStorage.getItem("offline")),
                warnings: [],
              }
            case "audio_apps":
              return root.apps
            case "status":
              return {
                running: true,
                peaks: { channels: [[0.1, 0.2]], mixes: [[0.2, 0.3]] },
                dropped: 0,
                clips: [],
                pluginFaults: [],
                appFaults: [],
                deviceFaults: [],
                underruns: 0,
                ...root.statusOverride,
              }
            case "list_plugins":
              return ["/example/TestFX.vst3"]
            case "cables":
              if (args.count !== null) root.cableStatus.count = args.count
              return root.cableStatus
            case "install_usbip":
              args.progress.onmessage({ step: "downloading", percent: 37 })
              root.usbProgress = args.progress
              if (root.holdSetup) await new Promise((resolve) => (root.finishSetup = resolve))
              if (root.setupError) throw root.setupError
              if (!root.missingAfterSetup) {
                root.cableStatus = { supported: true, count: 0, message: "USBip available." }
                sessionStorage.setItem("usbip", "installed")
              }
              return root.setupOutcome ?? "restart"
            case "pick_sound":
              return (root.existingPad = { name: "Bell", id: 32, seconds: 0.4 })
            case "start":
              if (root.fail) throw Error("Device disconnected")
              return
            case "edit_channel":
              if (root.holdChannel) await new Promise((resolve) => (root.finishChannel = resolve))
              if (root.badChannel) throw Error("Channel activation failed")
              return
            case "set_outputs":
              if (root.holdOutput) await new Promise((resolve) => (root.finishOutput = resolve))
              if (root.badOutput) throw Error("Headset unavailable")
              return
            case "remove_sound":
            case "stop":
            case "play_sound":
            case "sync_apps":
              return
            case "update":
              if (root.delayUpdate) await new Promise((resolve) => (root.acceptUpdate = resolve))
              return
            default:
              throw Error("Unexpected command " + command)
          }
        },
      }
    },
    { fresh, wave, missingUsbip }
  )
  await page.goto("http://hypewave.test/")
  await expect(page.locator('aside [aria-label="USB Microphone"]')).toBeVisible()
  await expect(page.locator("footer")).toContainText("Mixing")
  await expect(page.getByRole("button", { name: /^(Start|Stop) mixing$/ })).toHaveCount(0)
  expect(errors).toEqual([])
  return errors
}
const btn = (p: Page, name: string) => p.getByRole("button", { name, exact: true })
const calls = (p: Page, name: string) =>
  p.evaluate(
    (name) =>
      (window as any).calls
        .filter(([cmd]: [string]) => cmd === name)
        .map(([, params]: [string, unknown]) => params),
    name
  )

test("starts automatically and preserves manual routes, output isolation, live updates and effects", async ({
  page,
}) => {
  const errors = await setup(page)
  expect(await calls(page, "start")).toHaveLength(1)
  expect(await calls(page, "audio_apps")).toEqual([])
  await page.screenshot({ path: "artifacts/mixer.png" })
  await page.setViewportSize({ width: 1866, height: 985 })
  await page.screenshot({ path: "artifacts/wide.png" })
  await page.setViewportSize({ width: 1210, height: 750 })
  await btn(page, "Edit Microphone").click()
  await page.getByRole("dialog").getByText("USB Microphone").click()
  await btn(page, "Audio effects").click()
  await page.getByLabel("Compressor").check()
  await page.getByLabel("Noise gate").check()
  await page.getByLabel("VST3 effect").selectOption({ label: "TestFX.vst3" })
  await page.screenshot({ path: "artifacts/effects.png" })
  await btn(page, "Done").click()
  await page.getByLabel("Monitor device").selectOption("a")
  await btn(page, "Edit Stream Mix").click()
  await expect(btn(page, "Listen on Headphones Switch monitor")).toBeEnabled()
  await expect(btn(page, "Headphones Monitor")).toBeDisabled()
  await page.getByRole("dialog").getByText("Games Cable").click()
  await btn(page, "Done").click()
  await expect(page.locator("footer")).toContainText("Mixing")
  await expect(page.getByLabel("Monitor device")).toBeEnabled()
  expect((await calls(page, "set_outputs")).at(-1).outputs).toEqual([["a"], [], ["b"], []])
  const edits = (await calls(page, "edit_channel")).map((c) => c.edit)
  expect(edits[0]).toMatchObject({ kind: "sources", index: 0, sources: ["mic1"] })
  expect(edits[1]).toMatchObject({ kind: "effects", index: 0, plugin: "/example/TestFX.vst3" })
  await expect
    .poll(async () => (await calls(page, "update")).at(-1)?.levels.channels[0].effects)
    .toMatchObject({ compressor: true, gate: -48 })
  await btn(page, "Connect Microphone to Personal Mix").click()
  await btn(page, "Mute Microphone to Stream Mix").click()
  await page.getByLabel("Microphone to Personal Mix volume").fill("0.43")
  await expect
    .poll(async () => (await calls(page, "update")).at(-1)?.levels.channels[0].sends[0]?.gain)
    .toBe(0.43)
  const sends = (await calls(page, "update")).at(-1).levels.channels[0].sends
  expect(sends.map((s: any) => s.mute)).toEqual([false, false, true, false])
  await btn(page, "Disconnect Microphone to Personal Mix").click()
  await expect(page.locator("footer")).toContainText("Mixing")
  await page.reload()
  await expect(btn(page, "Unmute Microphone to Stream Mix")).toBeVisible()
  await expect(page.locator("footer")).toContainText("Mixing")
  expect((await calls(page, "start"))[0].plan.inputs[0]).toEqual({ sources: ["mic1"], plugin: null })
  expect(errors).toEqual([])
})

test("launch keeps available routes live and skips a saved offline output without losing its assignment", async ({
  page,
}) => {
  const errors = await setup(page)
  await page.getByLabel("Monitor device").selectOption("a")
  await btn(page, "Edit Stream Mix").click()
  await page.getByRole("dialog").getByText("Games Cable").click()
  await btn(page, "Done").click()
  await page.waitForFunction(() =>
    localStorage.getItem("hypewave.workspace.v1")?.includes("Games Cable")
  )
  await page.addInitScript(() => sessionStorage.setItem("offline", "a"))
  await page.reload()
  await expect(page.locator("footer")).toContainText("Mixing")
  await expect(page.getByText(/Offline · Headphones/)).toBeVisible()
  expect((await calls(page, "start"))[0].plan.outputs).toEqual([[], [], ["b"], []])
  await expect(page.getByLabel("Monitor device")).toHaveValue("a")
  await page.evaluate(() => sessionStorage.removeItem("offline"))
  await btn(page, "Refresh devices and apps").click()
  await expect(page.getByText(/Offline · Headphones/)).toHaveCount(0)
  await expect
    .poll(async () => (await calls(page, "start")).at(-1)?.plan.outputs)
    .toEqual([["a"], [], ["b"], []])
  await expect(page.locator("footer")).toContainText("Mixing")
  expect(errors).toEqual([])
})

test("create, connect and delete a channel while other sends keep their destinations", async ({
  page,
}) => {
  const errors = await setup(page)
  const count = (await calls(page, "start"))[0].plan.inputs.length
  await btn(page, "Create channel").click()
  const dialog = page.getByRole("dialog")
  await expect(dialog.getByText(/then select/)).toBeVisible()
  await dialog.getByLabel("Name", { exact: true }).fill("Test return")
  await dialog.getByText("USB Microphone", { exact: true }).click()
  await btn(page, "Mixes").click()
  await dialog.getByText("Personal Mix", { exact: true }).click()
  await btn(page, "Done").click()
  await expect(btn(page, "Disconnect Test return to Personal Mix")).toBeVisible()
  await expect
    .poll(async () => (await calls(page, "update")).at(-1)?.levels.channels.length)
    .toBe(count + 1)
  const added = (await calls(page, "edit_channel")).map((a) => a.edit)
  expect(added[0].kind).toBe("add")
  expect(added[0].strip.sends).toEqual([null, null, null, null])
  expect(added[1]).toEqual({ kind: "sources", index: count, sources: ["mic1"] })
  await btn(page, "Edit Microphone").click()
  await btn(page, "Remove channel").click()
  await btn(page, "Remove").click()
  await expect(dialog).toHaveCount(0)
  await expect(btn(page, "Disconnect Test return to Personal Mix")).toBeVisible()
  await expect.poll(async () => (await calls(page, "update")).at(-1)?.levels.channels.length).toBe(count)
  await expect.poll(async () => (await calls(page, "sync_apps")).at(-1)?.routes.length).toBe(count)
  expect((await calls(page, "edit_channel")).at(-1).edit).toEqual({ kind: "remove", index: 0 })
  await btn(page, "Edit Test return").click()
  await dialog.getByText("USB Microphone", { exact: true }).click()
  await btn(page, "Done").click()
  expect((await calls(page, "edit_channel")).at(-1).edit).toEqual({
    kind: "sources",
    index: count - 1,
    sources: [],
  })
  expect(await calls(page, "start")).toHaveLength(1)
  expect(await calls(page, "stop")).toHaveLength(0)
  expect(errors).toEqual([])
})

test("replace or retry effects live and preserve assignments when a change fails", async ({ page }) => {
  const errors = await setup(page)
  await page.evaluate(() => ((window as any).badChannel = true))
  await btn(page, "Edit Microphone").click()
  const dialog = page.getByRole("dialog")
  const mic = dialog.getByRole("button", { name: /USB Microphone/ })
  await mic.click()
  await expect(dialog.getByRole("alert")).toContainText("Channel unchanged")
  await expect(mic).toHaveAttribute("aria-pressed", "false")
  await btn(page, "Audio effects").click()
  const selector = page.getByLabel("VST3 effect", { exact: true })
  await selector.selectOption({ label: "TestFX.vst3" })
  await expect(selector).toHaveValue("")
  await page.evaluate(() => ((window as any).badChannel = false))
  await selector.selectOption({ label: "TestFX.vst3" })
  await btn(page, "Save to channel").click()
  const enabled = page.getByLabel("Enable TestFX.vst3")
  await page.evaluate(() => ((window as any).statusOverride = { pluginActivity: [["unchanged"]] }))
  await expect(dialog.getByText(/Audio unchanged/)).toBeVisible()
  await page.evaluate(() => ((window as any).statusOverride = { pluginActivity: [["changed"]] }))
  await expect(dialog.getByText(/Audio changed/)).toBeVisible()
  await enabled.uncheck()
  await expect(dialog.getByText(/Audio changed/)).toHaveCount(0)
  expect((await calls(page, "edit_channel")).at(-1).edit).toEqual({
    kind: "effects",
    index: 0,
    plugin: null,
    inserts: [],
  })
  await enabled.check()
  await page.evaluate(
    () => ((window as any).statusOverride = { pluginFaults: ["TestFX · stopped responding"] })
  )
  await btn(page, "Retry effects").click()
  expect((await calls(page, "edit_channel")).at(-1).edit.inserts[0].path).toBe("/example/TestFX.vst3")
  await page.evaluate(() => ((window as any).badChannel = true))
  await enabled.click()
  await expect(enabled).toBeChecked()
  await btn(page, "Remove channel").click()
  await btn(page, "Remove").click()
  await expect(dialog.getByRole("alert")).toContainText("Channel unchanged")
  await btn(page, "Cancel").click()
  await btn(page, "Done").click()
  await expect(btn(page, "Edit Microphone")).toBeVisible()
  expect(await calls(page, "stop")).toHaveLength(0)
  expect(errors).toEqual([])
})

test("switch headphones and mixes during playback without reopening inputs or muting other destinations", async ({
  page,
}) => {
  const errors = await setup(page)
  const monitor = page.getByLabel("Monitor device")
  const mix = page.getByLabel("Monitor mix")
  await monitor.selectOption("a")
  await expect
    .poll(async () => (await calls(page, "set_outputs")).at(-1)?.outputs)
    .toEqual([["a"], [], [], []])
  await mix.selectOption({ label: "Stream Mix" })
  await expect
    .poll(async () => (await calls(page, "set_outputs")).at(-1)?.outputs)
    .toEqual([[], [], ["a"], []])
  await btn(page, "Edit Discord Mix").click()
  const dialog = page.getByRole("dialog")
  await dialog.getByText("Games Cable", { exact: true }).click()
  await expect
    .poll(async () => (await calls(page, "set_outputs")).at(-1)?.outputs)
    .toEqual([[], ["b"], ["a"], []])
  await dialog.getByRole("button", { name: /Listen on Headphones/ }).click()
  await btn(page, "Done").click()
  await expect(mix).toHaveValue("1")
  await expect(monitor.locator('option[value="b"]')).toBeDisabled()
  await expect
    .poll(async () => (await calls(page, "set_outputs")).at(-1)?.outputs)
    .toEqual([[], ["b", "a"], [], []])
  await monitor.selectOption("")
  await expect
    .poll(async () => (await calls(page, "set_outputs")).at(-1)?.outputs)
    .toEqual([[], ["b"], [], []])
  await btn(page, "Virtual devices").click()
  await dialog.getByRole("button", { name: /Headphones.*Listen here/ }).click()
  await btn(page, "Done").click()
  await expect(monitor).toHaveValue("a")
  expect(await calls(page, "start")).toHaveLength(1)
  expect(await calls(page, "stop")).toHaveLength(0)
  expect(errors).toEqual([])
})

test("failed monitor change preserves the previous route and a late result cannot alter a failed session", async ({
  page,
}) => {
  const errors = await setup(page)
  const monitor = page.getByLabel("Monitor device")
  await monitor.selectOption("a")
  await page.evaluate(() => {
    ;(window as any).badOutput = true
  })
  await monitor.selectOption("b")
  await expect(page.getByRole("alert")).toContainText("Headset unavailable")
  await expect(monitor).toHaveValue("a")
  await page.evaluate(() => {
    const w = window as any
    w.badOutput = false
    w.holdOutput = true
  })
  await monitor.selectOption("b")
  await expect(monitor).toBeDisabled()
  await page.evaluate(() => ((window as any).statusOverride = { running: false, fault: "Lost session" }))
  await expect(btn(page, "Retry audio")).toBeVisible()
  await page.evaluate(() => {
    ;(window as any).finishOutput()
  })
  await expect(monitor).toBeEnabled()
  await expect(monitor).toHaveValue("a")
  await page.evaluate(() => ((window as any).statusOverride = {}))
  await btn(page, "Retry audio").click()
  await expect(page.locator("footer")).toContainText("Mixing")
  expect((await calls(page, "start")).at(-1).plan.outputs).toEqual([["a"], [], [], []])
  expect(errors).toEqual([])
})

test("pin a plugin across launches, bypass it, and remove it without changing the routes", async ({
  page,
}) => {
  const errors = await setup(page)
  const edit = async () => {
    await btn(page, "Edit Game").click()
    await btn(page, "Audio effects").click()
  }
  await edit()
  await page.getByLabel("VST3 effect").selectOption({ label: "TestFX.vst3" })
  await btn(page, "Save to channel").click()
  await expect(page.getByLabel("Enable TestFX.vst3")).toBeChecked()
  await btn(page, "Done").click()
  await page.reload()
  await expect(page.locator("footer")).toContainText("Mixing")
  const first = (await calls(page, "start"))[0].plan
  expect(first.inputs[2].plugin).toBeNull()
  expect(first.inputs[2].inserts).toEqual([{ path: "/example/TestFX.vst3", state: null }])
  await edit()
  await page.getByLabel("Enable TestFX.vst3").uncheck()
  await page.screenshot({ path: "artifacts/saved-effect.png" })
  await btn(page, "Done").click()
  await expect(page.locator("footer")).toContainText("Mixing")
  expect((await calls(page, "edit_channel")).at(-1).edit).toMatchObject({
    kind: "effects",
    index: 2,
    inserts: [],
  })
  expect(await calls(page, "start")).toHaveLength(1)
  expect(await calls(page, "update")).toHaveLength(0)
  await edit()
  await btn(page, "Remove TestFX.vst3").click()
  await btn(page, "Done").click()
  await page.reload()
  await edit()
  await expect(page.getByLabel("Enable TestFX.vst3")).toHaveCount(0)
  expect(errors).toEqual([])
})

test("opt-in detection, per-category controls, custom names, exclusions and live arrival", async ({
  page,
}) => {
  const errors = await setup(page)
  await btn(page, "Auto-detect").click()
  await expect(page.getByLabel("Automatically add apps")).not.toBeChecked()
  await page.getByLabel("Automatically add apps").check()
  await page.getByLabel("Detect Games").uncheck()
  await page.getByRole("button", { name: /Browsers.*Chrome/ }).click()
  await page.getByLabel("Also match").fill("player.exe")
  await page.getByLabel("Browsers channel").selectOption({ label: "Browser" })
  await page.screenshot({ path: "artifacts/detection.png" })
  await expect
    .poll(async () => (await calls(page, "sync_apps")).at(-1)?.routes.flat())
    .toEqual(["app:2:22:chrome", "app:7:77:player"])
  await page.getByLabel("Never add").fill("CHROME")
  await expect
    .poll(async () => (await calls(page, "sync_apps")).at(-1)?.routes[4])
    .toEqual(["app:7:77:player"])
  await page.evaluate(() => {
    ;(window as any).apps = [{ id: "app:11:82:firefox", name: "Firefox" }]
  })
  await expect
    .poll(async () => (await calls(page, "sync_apps")).at(-1)?.routes[4], { timeout: 7500 })
    .toEqual(["app:11:82:firefox"])
  await page.getByLabel("Automatically add apps").uncheck()
  await expect.poll(async () => (await calls(page, "sync_apps")).at(-1)?.routes.flat()).toEqual([])
  expect((await calls(page, "start")).length).toBe(1)
  expect(await calls(page, "stop")).toEqual([])
  expect(errors).toEqual([])
})

test("manual app wins and an unambiguous cable can pick a category destination", async ({ page }) => {
  await setup(page)
  await btn(page, "Edit Browser").click()
  await page.getByRole("dialog").getByText("Chrome").click()
  await btn(page, "Done").click()
  await btn(page, "Edit Chat Mix").click()
  await page.getByRole("dialog").getByText("Games Cable").click()
  await btn(page, "Done").click()
  await btn(page, "Auto-detect").click()
  await page.getByLabel("Automatically add apps").check()
  await expect(page.getByLabel("Games channel").locator("option").first()).toHaveText("Auto · Game")
  await expect(page.getByLabel("Voice chat channel").locator("option").first()).toHaveText(
    "Auto · Voice chat"
  )
  await btn(page, "Done").click()
  await btn(page, "Create channel").click()
  await page.getByRole("textbox", { name: "Name", exact: true }).fill("Special")
  await btn(page, "Mixes").click()
  await page.getByRole("dialog").getByText("Chat Mix").click()
  await btn(page, "Done").click()
  await btn(page, "Auto-detect").click()
  await expect(page.getByLabel("Games channel").locator("option").first()).toHaveText("Auto · Special")
  await page.getByLabel("Games channel").selectOption({ label: "Game" })
  await btn(page, "Done").click()
  await expect
    .poll(async () => (await calls(page, "sync_apps")).at(-1)?.routes.flat())
    .toEqual(["app:6:66:hero"])
  expect((await calls(page, "edit_channel"))[0].edit.sources).toEqual(["app:2:22:chrome"])
})

test("a restarted app needs an explicit, unambiguous replacement and keeps its sends", async ({
  page,
}) => {
  const errors = await setup(page)
  await btn(page, "Edit Browser").click()
  await page.getByRole("dialog").getByText("Chrome").click()
  await btn(page, "Done").click()
  await btn(page, "Mute Browser to Stream Mix").click()
  await page.evaluate(() => {
    ;(window as any).apps = [
      { id: "app:4:40:chrome", name: "Chrome (4)" },
      { id: "app:5:50:chrome", name: "Chrome (5)" },
    ]
  })
  await btn(page, "Edit Browser").click()
  await btn(page, "Refresh list").click()
  await expect(page.getByText("Chrome · Unavailable", { exact: true })).toBeVisible()
  await expect(page.getByRole("button", { name: /Reconnect Chrome/ })).toHaveCount(0)
  await page.evaluate(() => {
    ;(window as any).apps = [{ id: "app:5:50:chrome", name: "Chrome" }]
  })
  await btn(page, "Refresh list").click()
  await btn(page, "Reconnect Chrome").click()
  await btn(page, "Done").click()
  await expect(page.locator("footer")).toContainText("Mixing")
  expect((await calls(page, "edit_channel")).at(-1).edit.sources).toEqual(["app:5:50:chrome"])
  expect((await calls(page, "update")).at(-1).levels.channels[4].sends[2].mute).toBe(true)
  expect(errors).toEqual([])
})

test("an oversized auto-detect list stays within the engine limit and preserves manual sources", async ({
  page,
}) => {
  const errors = await setup(page)
  await page.evaluate(() => {
    ;(window as any).apps = Array.from({ length: 60 }, (_, i) => ({
      id: "app:" + (i + 1) + ":10:chrome",
      name: "Chrome (" + (i + 1) + ")",
    }))
  })
  await btn(page, "Auto-detect").click()
  await page.getByLabel("Automatically add apps").check()
  await btn(page, "Done").click()
  await expect(page.getByText(/Skipped 13 detected apps/)).toBeVisible()
  await expect.poll(async () => (await calls(page, "sync_apps")).at(-1)?.routes.flat().length).toBe(47)
  const { plan } = (await calls(page, "start"))[0]
  expect(plan.inputs[5].sources).toEqual(["board"])
  expect(await calls(page, "stop")).toHaveLength(0)
  expect(errors).toEqual([])
})

test("device warnings keep routes active and a failed worker offers audio recovery", async ({
  page,
}) => {
  const errors = await setup(page)
  await page.evaluate(() => {
    ;(window as any).statusOverride = {
      deviceFaults: ["Mix 2 · Output disconnected."],
      underruns: 1,
      glitches: 2,
      dropped: 12,
    }
  })
  await expect(page.getByText("Mix 2 · Output disconnected.")).toBeVisible()
  await expect(page.getByText("1 underrun", { exact: true })).toBeVisible()
  await expect(page.getByText("2 device glitches", { exact: true })).toBeVisible()
  await expect(page.getByText("12 dropped frames", { exact: true })).toBeVisible()
  await expect(page.locator("footer")).toContainText("Mixing")
  await page.evaluate(() => {
    ;(window as any).statusOverride = { running: false, fault: "Audio worker exited." }
  })
  await expect(btn(page, "Retry audio")).toBeVisible()
  await expect(page.getByRole("alert")).toContainText("Audio worker exited")
  expect(await calls(page, "stop")).toHaveLength(1)
  await btn(page, "Guides").click()
  await btn(page, "App routing").click()
  await expect(page.getByText(/On Windows 10/)).toBeVisible()
  await page.setViewportSize({ width: 840, height: 585 })
  await page.screenshot({ path: "artifacts/reliability/routing-help.png" })
  expect(errors).toEqual([])
})

test("sound pads wait for a pending mute and Stop all cancels queued playback", async ({ page }) => {
  const errors = await setup(page)
  for (const cancel of [false, true]) {
    await page.evaluate(() => {
      const root = window as any
      root.delayUpdate = true
      root.acceptUpdate = null
    })
    await btn(page, cancel ? "Unmute SFX to Stream Mix" : "Mute SFX to Stream Mix").click()
    await page.waitForFunction(() => !!(window as any).acceptUpdate)
    await btn(page, "Soundboard").click()
    if (!cancel) await btn(page, "Add sounds").first().click()
    await page.getByText("Bell").click()
    if (cancel) await btn(page, "Stop all").click()
    const before = await calls(page, "play_sound")
    expect(before.map((c: any) => c.id)).toEqual(cancel ? [32, null] : [])
    await page.evaluate(() => {
      const root = window as any
      root.delayUpdate = false
      root.acceptUpdate()
    })
    await btn(page, "Mixer").click()
    await expect
      .poll(async () => (await calls(page, "play_sound")).map((c: any) => c.id))
      .toEqual(cancel ? [32, null] : [32])
  }
  expect(errors).toEqual([])
})

test("soundboard, flow, cable inspection, failure recovery and layout", async ({ page }) => {
  const errors = await setup(page)
  await btn(page, "Audio Flow").click()
  await page.getByRole("button", { name: "Music", exact: true }).click()
  await page.screenshot({ path: "artifacts/flow.png" })
  await btn(page, "Show all").click()
  await page.getByRole("complementary").getByRole("button", { name: "Soundboard" }).click()
  await btn(page, "Add sounds").first().click()
  await expect(page.getByText("Bell")).toBeVisible()
  await page.evaluate(() => {
    ;(window as any).statusOverride = { running: false, fault: "Device disconnected" }
  })
  await expect(page.getByRole("alert")).toContainText("Device disconnected")
  await page.evaluate(() => {
    ;(window as any).statusOverride = {}
  })
  await btn(page, "Retry audio").click()
  await expect(page.locator("footer")).toContainText("Mixing")
  await page.getByText("Bell").click()
  expect((await calls(page, "play_sound"))[0]).toEqual({ id: 32, overlap: true })
  await btn(page, "Stop all").click()
  expect((await calls(page, "play_sound"))[1].id).toBeNull()
  await btn(page, "Virtual devices").click()
  await expect(page.getByText("No transport")).toBeVisible()
  expect(await calls(page, "cables")).toEqual([{ count: null }, { count: null }])
  await expect(btn(page, "Download and install USBip")).toHaveCount(0)
  await expect(btn(page, "Set up cables")).toHaveCount(0)
  await btn(page, "Done").click()
  await btn(page, "Mixer").click()
  await page.setViewportSize({ width: 830, height: 545 })
  await btn(page, "Compact view").click()
  await expect(page.locator("footer")).toBeInViewport()
  await page.screenshot({ path: "artifacts/compact.png" })
  await btn(page, "Create mix").click()
  await page.getByRole("textbox", { name: "Name", exact: true }).fill("Solo")
  await btn(page, "Done").click()
  await expect(btn(page, "Edit Solo")).toBeVisible()
  await expect(btn(page, "Create mix")).toBeDisabled()
  expect((await calls(page, "start")).at(-1).plan.outputs).toHaveLength(5)
  await btn(page, "Edit Solo").click()
  await btn(page, "Remove mix").click()
  await btn(page, "Remove").click()
  await expect(btn(page, "Create mix")).toBeEnabled()
  expect((await calls(page, "start")).at(-1).plan.outputs).toHaveLength(4)
  expect(errors).toEqual([])
})

test("USBip prompt is optional, remembers dismissal, and leaves setup in Virtual devices", async ({
  page,
}) => {
  const errors = await setup(page, false, false, true)
  await expect(btn(page, "Set up cables")).toBeVisible()
  await page.screenshot({ path: "artifacts/usb-offer.png" })
  await btn(page, "Not now").click()
  await page.reload()
  await expect(page.locator("footer")).toContainText("Mixing")
  await expect(btn(page, "Set up cables")).toHaveCount(0)
  await btn(page, "Virtual devices").click()
  await expect(btn(page, "Download and install USBip")).toBeVisible()
  await expect(page.getByText(/briefly disconnects USB devices/)).toBeVisible()
  await page.screenshot({ path: "artifacts/usb-install.png" })
  await page.setViewportSize({ width: 830, height: 545 })
  await btn(page, "Download and install USBip").scrollIntoViewIfNeeded()
  await expect(btn(page, "Download and install USBip")).toBeInViewport()
  expect(await calls(page, "install_usbip")).toEqual([])
  expect(await calls(page, "stop")).toEqual([])
  expect(errors).toEqual([])
})

test("USBip download and verification survive closing the dialog and do not attach a device or restart audio", async ({
  page,
}) => {
  const errors = await setup(page, false, false, true)
  await btn(page, "Set up cables").click()
  await page.evaluate(() => {
    ;(window as any).holdSetup = true
  })
  await btn(page, "Download and install USBip").click()
  await expect(page.getByText(/Downloading USBip · 37%/)).toBeVisible()
  await btn(page, "Done").click()
  await page.evaluate(() => (window as any).usbProgress.onmessage({ step: "verifying" }))
  await expect(page.getByText(/Checking the download/)).toBeVisible()
  await btn(page, "View setup").click()
  await expect(btn(page, "Download and install USBip")).toHaveCount(0)
  await expect(btn(page, "Check availability")).toBeDisabled()
  await page.evaluate(() => (window as any).usbProgress.onmessage({ step: "installing" }))
  await expect(page.getByText(/Approve the Windows prompt/)).toBeVisible()
  await page.evaluate(() => (window as any).finishSetup())
  await expect(page.getByText(/Restart Windows when ready/)).toBeVisible()
  await expect(page.getByLabel("Cable count")).toHaveCount(0)
  await expect(btn(page, "Download and install USBip")).toHaveCount(0)
  expect(await calls(page, "install_usbip")).toHaveLength(1)
  expect((await calls(page, "cables")).every((c) => c.count === null)).toBe(true)
  expect(await calls(page, "start")).toHaveLength(1)
  expect(await calls(page, "stop")).toEqual([])
  await page.reload()
  await btn(page, "Choose cables").click()
  await expect(btn(page, "Download and install USBip")).toHaveCount(0)
  await expect(btn(page, "Apply")).toBeEnabled()
  expect(await calls(page, "install_usbip")).toHaveLength(0)
  await btn(page, "Apply").click()
  await expect(page.getByText(/1 requested this session/)).toBeVisible()
  await btn(page, "Done").click()
  await page.reload()
  await expect(page.locator("footer")).toContainText("Mixing")
  await expect(btn(page, "Choose cables")).toHaveCount(0)
  await expect(btn(page, "Set up cables")).toHaveCount(0)
  expect(errors).toEqual([])
})

test("USBip setup can recover from a rejected download or cancelled approval and verifies detection before Apply", async ({
  page,
}) => {
  const errors = await setup(page, false, false, true)
  await btn(page, "Set up cables").click()
  for (const message of ["USBip failed the SHA-256 check.", "Windows approval was cancelled."]) {
    await page.evaluate((message) => {
      ;(window as any).setupError = message
    }, message)
    await btn(page, message.includes("SHA") ? "Download and install USBip" : "Retry USBip setup").click()
    await expect(page.getByText(message)).toBeVisible()
    await expect(btn(page, "Retry USBip setup")).toBeEnabled()
  }
  await page.evaluate(() => {
    const root = window as any
    root.setupError = null
    root.missingAfterSetup = true
    root.setupOutcome = "installed"
  })
  await btn(page, "Retry USBip setup").click()
  await expect(page.getByText(/still unavailable/)).toBeVisible()
  await expect(page.getByLabel("Cable count")).toHaveCount(0)
  await page.evaluate(() => {
    ;(window as any).missingAfterSetup = false
  })
  await btn(page, "Retry USBip setup").click()
  await expect(page.getByText(/USBip detected/)).toBeVisible()
  await expect(page.getByLabel("Cable count")).toHaveValue("1")
  await expect(btn(page, "Retry USBip setup")).toHaveCount(0)
  expect(await calls(page, "stop")).toEqual([])
  await btn(page, "Apply").click()
  await expect(page.getByText(/1 requested this session/)).toBeVisible()
  await expect(page.locator("footer")).toContainText("Mixing")
  expect((await calls(page, "cables")).filter((c) => c.count !== null)).toEqual([{ count: 1 }])
  expect(errors).toEqual([])
})

test("USBip setup appears on the first-run connection step without downloading automatically", async ({
  page,
}) => {
  const errors = await setup(page, true, false, true)
  await expect(btn(page, "Skip setup")).toBeVisible()
  await expect(btn(page, "Set up cables")).toHaveCount(0)
  await page.getByRole("button", { name: /Stream on Twitch/ }).click()
  await expect(btn(page, "Download and install USBip")).toBeVisible()
  expect(await calls(page, "install_usbip")).toEqual([])
  expect(errors).toEqual([])
})

test("skippable setup creates a separate Twitch replay and warns if music is reconnected", async ({
  page,
}) => {
  const errors = await setup(page, true)
  await expect(btn(page, "Skip setup")).toBeVisible()
  await page.screenshot({ path: "artifacts/setup.png" })
  await page.getByRole("button", { name: /Stream on Twitch/ }).click()
  await page.getByLabel("Music app").selectOption("app:7:77:player")
  await page.getByRole("combobox", { name: "Microphone", exact: true }).selectOption("mic1")
  await btn(page, "Review layout").click()
  await page.screenshot({ path: "artifacts/stream-review.png" })
  await btn(page, "Use this layout").click()
  await expect(page.getByText("Music channel excluded from VOD")).toBeVisible()
  await page.getByLabel("Streaming app").selectOption({ label: "Meld Studio" })
  await expect(page.getByText("Exclude music in Meld")).toBeVisible()
  await page.getByLabel("Streaming app").selectOption({ label: "Streamlabs Desktop" })
  await expect(page.getByText(/In Streamlabs Desktop/)).toBeVisible()
  await page.screenshot({ path: "artifacts/guides.png" })
  await btn(page, "Open mixer").click()
  await btn(page, "Connect Music to VOD Mix").click()
  await btn(page, "Disconnect music").click()
  await expect(page.locator("footer")).toContainText("Mixing")
  const plan = (await calls(page, "start")).at(-1).plan
  expect(plan.inputs[3].sources).toEqual(["app:7:77:player"])
  expect(plan.levels.channels[3].sends[2]).toBeNull()
  expect(plan.levels.channels[0].sends[2].gain).toBe(1)
  expect(plan.levels.channels[1].sends[2].gain).toBeGreaterThan(0)
  await btn(page, "Guides").click()
  await btn(page, "Undo layout").click()
  await expect(btn(page, "Edit Discord Mix")).toBeVisible()
  expect(errors).toEqual([])
})

test("declining the Wave Link offer is remembered independently of setup and remains available in Settings", async ({
  page,
}) => {
  await setup(page, true, true)
  await page.screenshot({ path: "artifacts/offer.png" })
  await btn(page, "No thanks").click()
  await btn(page, "Skip setup").click()
  await page.reload()
  await expect(page.locator("footer")).toContainText("Mixing")
  await expect(page.getByRole("dialog")).toHaveCount(0)
  expect(await calls(page, "wave_available")).toEqual([])
  await btn(page, "Settings").click()
  await page.getByRole("dialog").getByText("Import or export").click()
  await expect(page.getByText("Import from Wave Link")).toBeVisible()
  expect(await calls(page, "preview_file")).toEqual([])
})

test("imports a Wave Link preview only after confirmation and preserves routes and effect state", async ({
  page,
}) => {
  const errors = await setup(page, true, true)
  await page.evaluate(() => {
    const level = { gain: 1, mute: false }
    ;(window as any).documentToImport = {
      wave: {
        mixes: [{ name: "Personal Mix", level, outputs: [{ name: "Headphones", level }] }],
        channels: [
          {
            name: "Game",
            level,
            sends: [{ gain: 0.42, mute: true }],
            device: "Game",
            hardware: false,
            board: false,
            apps: ["Hero"],
            inserts: [
              {
                name: "Test FX",
                file: "TestFX.vst3",
                path: "/example/TestFX.vst3",
                state: "YQ==",
                bypass: false,
                reason: null,
              },
            ],
          },
        ],
        warnings: [],
        overlap: true,
      },
      pads: null,
    }
  })
  await btn(page, "Review setup").click()
  await expect(page.getByText("1 channel · 1 mix")).toBeVisible()
  await expect(page.getByLabel(/Reconnect 1 saved app/)).not.toBeChecked()
  await page.getByLabel(/Reconnect 1 saved app/).check()
  await page.getByLabel(/Enable 1 matched/).check()
  await btn(page, "Import").click()
  await expect(btn(page, "Unmute Game to Personal Mix")).toBeVisible()
  await page.reload()
  await expect(btn(page, "Unmute Game to Personal Mix")).toBeVisible()
  await expect(page.locator("footer")).toContainText("Mixing")
  const plan = (await calls(page, "start"))[0].plan
  expect(plan.outputs).toEqual([["a"]])
  expect(plan.inputs[0].inserts[0].state).toBe("YQ==")
  expect(plan.levels.channels[0].sends[0]).toEqual({ gain: 0.42, mute: true })
  await expect
    .poll(async () => (await calls(page, "sync_apps")).at(-1)?.routes[0])
    .toEqual(["app:6:66:hero"])
  expect(errors).toEqual([])
})

test("board sharing excludes mixer data and preserves recipient levels. Invalid documents do not commit", async ({
  page,
}) => {
  const errors = await setup(page)
  await btn(page, "Mute Game to Stream Mix").click()
  await btn(page, "Import or export").click()
  await page.getByText("Soundboard only").click()
  await expect(page.getByText("Export saved to your computer.")).toBeVisible()
  const exp = (await calls(page, "export_file"))[0]
  expect(exp.board).toBe(true)
  expect(exp.mixer).toBeNull()
  await page.getByText("Mixer only").click()
  await page.getByText("Everything").click()
  await expect
    .poll(async () => (await calls(page, "export_file")).map((p: any) => [!!p.mixer, p.board]))
    .toEqual([
      [false, true],
      [true, false],
      [true, true],
    ])
  await page.screenshot({ path: "artifacts/backup.png" })
  await page.evaluate(() => {
    ;(window as any).documentToImport = { pads: [{ name: "Gift", id: 5, seconds: 2 }], overlap: true }
  })
  await btn(page, "Open .hypewave").click()
  await btn(page, "Import").click()
  await expect(page.getByText("Gift")).toBeVisible()
  await btn(page, "Mixer").click()
  await expect(btn(page, "Unmute Game to Stream Mix")).toBeVisible()
  await btn(page, "Import or export").click()
  await page.evaluate(() => {
    ;(window as any).documentToImport = { profile: { channels: "bad" }, pads: [] }
  })
  await btn(page, "Open .hypewave").click()
  await expect(page.getByRole("alert")).toContainText("invalid settings")
  expect((await calls(page, "finish_file")).map((p: any) => p.action)).toEqual(["replace", "cancel"])
  expect(errors).toEqual([])
})

test("append a friend's board without changing the recipient's mixer, existing pads or playback preference", async ({
  page,
}) => {
  const errors = await setup(page)
  await btn(page, "Mute Game to Stream Mix").click()
  await page.getByRole("complementary").getByRole("button", { name: "Soundboard" }).click()
  await btn(page, "Add sounds").first().click()
  await page.getByLabel("Allow overlap").uncheck()
  await btn(page, "Import or export").click()
  await page.getByText("Mixer only").click()
  await expect(page.getByText("Export saved to your computer.")).toBeVisible()
  const before = (await calls(page, "export_file"))[0]
  expect(before.mixer.channels[2].sends[2].mute).toBe(true)
  await page.evaluate(() => {
    ;(window as any).documentToImport = { pads: [{ name: "Gift", id: 5, seconds: 2 }], overlap: true }
  })
  await btn(page, "Open .hypewave").click()
  await expect(page.getByLabel("Soundboard import mode")).toHaveValue("append")
  await btn(page, "Import").click()
  await expect(page.getByText("Gift")).toBeVisible()
  await expect(page.getByText("Bell")).toBeVisible()
  await expect(page.getByLabel("Allow overlap")).not.toBeChecked()
  await btn(page, "Import or export").click()
  await page.getByText("Mixer only").click()
  await expect(page.getByText("Export saved to your computer.")).toBeVisible()
  expect((await calls(page, "export_file"))[1]).toEqual(before)
  expect((await calls(page, "finish_file"))[0].action).toBe("append")
  expect(errors).toEqual([])
})

test("restore mixer and complete backups with saved apps and no expired process IDs", async ({
  page,
}) => {
  const errors = await setup(page)
  await btn(page, "Mute Game to Stream Mix").click()
  await btn(page, "Edit Game").click()
  await page.getByRole("dialog").getByText("Hero").click()
  await btn(page, "Done").click()
  for (const both of [false, true]) {
    await btn(page, "Import or export").click()
    await page.getByText(both ? "Everything" : "Mixer only").click()
    await expect(page.getByText("Export saved to your computer.")).toBeVisible()
    const exp = (await calls(page, "export_file")).at(-1)
    expect(exp.mixer.channels[2].linked).toEqual(["Hero"])
    expect(JSON.stringify(exp.mixer)).not.toContain("app:6:66:hero")
    expect(exp.mixer).not.toHaveProperty("overlap")
    await btn(page, "Done").click()
    await btn(page, "Unmute Game to Stream Mix").click()
    await page.evaluate(({ mixer, board }) => {
      ;(window as any).documentToImport = {
        profile: mixer,
        pads: board ? [{ name: "Gift", id: 5, seconds: 2 }] : null,
        overlap: false,
      }
    }, exp)
    await btn(page, "Import or export").click()
    await btn(page, "Open .hypewave").click()
    if (!both) await page.getByLabel(/Reconnect 1 saved app/).check()
    await btn(page, "Import").click()
    await expect(btn(page, "Unmute Game to Stream Mix")).toBeVisible()
    expect((await calls(page, "finish_file")).at(-1).action).toBe(both ? "replace" : "keep")
  }
  expect(await calls(page, "start")).toHaveLength(3)
  await expect
    .poll(async () => (await calls(page, "sync_apps")).at(-1)?.routes[2])
    .toEqual(["app:6:66:hero"])
  expect(errors).toEqual([])
})
test("local access and analytics preferences stay outside backups and apply through mixer controls", async ({
  page,
}) => {
  const errors = await setup(page)
  expect(await calls(page, "agent_access")).toEqual([])
  await btn(page, "Edit Game").click()
  await btn(page, "Audio effects").click()
  await page.getByLabel("VST3 effect").selectOption({ label: "TestFX.vst3" })
  await btn(page, "Done").click()
  const send = (order: unknown) =>
    page.evaluate(async (order) => {
      const w = window as any
      w.reply = null
      await w.bridge.onmessage({ id: "cmd", order, expires: Date.now() + 8000 })
      return w.reply
    }, order)
  await btn(page, "Settings").click()
  await expect(page.getByLabel("Local agent control")).not.toBeChecked()
  await expect(page.getByLabel("Share basic usage counts")).toBeChecked()
  await page.getByLabel("Share basic usage counts").uncheck()
  await page.getByLabel("Local agent control").check()
  await btn(page, "Done").click()
  const current = await send({ action: "snapshot" })
  expect(current.channels[2].plugins[0].name).toBe("TestFX.vst3")
  expect(JSON.stringify(current)).not.toContain("/example/")
  const order = { action: "route", channel: "Game", mix: "Stream Mix", gain: 0.51, mute: true }
  expect((await send({ ...order, gain: 5 })).error).toContain("between")
  expect((await send(order)).accepted).toBe(true)
  await expect(btn(page, "Unmute Game to Stream Mix")).toBeVisible()
  expect(
    (await send({ action: "effects", channel: "Game", compressor: true, gate: -49 })).accepted
  ).toBe(true)
  const fx = { action: "plugin_parameters", channel: "Game", slot: 1 }
  expect((await send(fx)).parameters[0].name).toEqual("Gain")
  expect((await send({ ...fx, action: "set_parameter", parameter: 15, value: 0.5 })).error).toContain(
    "writable"
  )
  expect(
    (await send({ ...fx, action: "set_parameter", parameter: 14, value: 0.375 })).savedForNextStart
  ).toBe(true)
  await btn(page, "Import or export").click()
  expect((await send(order)).error).toContain("dialog")
  await page.getByText("Everything").click()
  await expect(page.getByText("Export saved to your computer.")).toBeVisible()
  const data = (await calls(page, "export_file"))[0]
  expect(data.mixer.channels[2].inserts[0].parameters).toEqual({ "14": 0.375 })
  expect(JSON.stringify(data)).not.toMatch(/localControl|usage|agent_access|\/example\//)
  await btn(page, "Done").click()
  await page.reload()
  await expect(btn(page, "Local control on")).toBeVisible()
  expect((await send({ action: "snapshot" })).running).toBe(true)
  const plan = (await calls(page, "start"))[0].plan
  expect(plan.inputs[2].inserts[0].parameters).toEqual({ "14": 0.375 })
  expect(plan.levels.channels[2].effects.gate).toBe(-49)
  expect(plan.levels.channels[2].sends[2]).toEqual({ gain: 0.51, mute: true })
  expect((await send(fx)).overrides).toEqual({ "14": 0.375 })
  expect((await send({ action: "transport", running: false })).error).toContain("Unknown")
  expect(
    (await send({ action: "source", channel: "Game", source: "Hero", attach: true })).accepted
  ).toBe(true)
  expect(
    (await send({ action: "output", mix: "Stream Mix", output: "Games Cable", attach: true })).accepted
  ).toBe(true)
  expect((await calls(page, "edit_channel")).at(-1).edit.sources).toEqual(["app:6:66:hero"])
  expect((await calls(page, "set_outputs")).at(-1).outputs[2]).toEqual(["b"])
  await btn(page, "Edit Game").click()
  await btn(page, "Audio effects").click()
  await btn(page, "Clear overrides for TestFX.vst3").click()
  await btn(page, "Done").click()
  expect((await send(fx)).overrides).toEqual({})
  await btn(page, "Settings").click()
  await expect(page.getByLabel("Share basic usage counts")).not.toBeChecked()
  await page.getByLabel("Local agent control").uncheck()
  await btn(page, "Done").click()
  await page.reload()
  await expect(page.locator("footer")).toContainText("Mixing")
  expect(await calls(page, "agent_access")).toEqual([])
  expect(errors).toEqual([])
})
