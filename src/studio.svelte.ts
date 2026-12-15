import { Channel as Bridge, invoke, isTauri } from "@tauri-apps/api/core"
import { detect, normalize } from "./detection"
import type { Channel } from "./model"
import {
  activeInserts,
  type Insert,
  type Profile,
  key,
  restore,
  levels,
  plan,
  outputs,
  board,
  tone,
  type Status,
  type CableStatus,
  type Inventory,
  type Device,
  type Clip,
} from "./model"

type InstallProgress = { step: "downloading"; percent: number } | { step: "verifying" | "installing" }
const cableOfferKey = "hypewave.usbipOffer.v1"
type CableOffer = "dismissed" | "finish" | null
function savedCableOffer(): CableOffer {
  try {
    const value = localStorage.getItem(cableOfferKey)
    return value === "dismissed" || value === "finish" ? value : null
  } catch {
    return null
  }
}

class Studio {
  profile = $state(restore())
  inventory = $state.raw<Inventory>({ inputs: [], outputs: [], apps: [], warnings: [] })
  status = $state.raw<Status | null>(null)
  sources = $derived([...this.inventory.inputs, ...this.inventory.apps, board, tone])
  running = $state(false)
  busy = $state("")
  private reconnect = false
  switching = $state(false)
  editing = $state(false)
  resizing = $state(false)
  locked = $derived(this.switching || this.editing || !!this.busy)
  outputError = $state("")
  scanning = $state(false)
  error = $state("")
  clips = $state<Clip[]>([])
  detection = $derived(detect(this.profile, this.inventory.apps))
  detected = $derived(this.detection.matches)
  scanError = $state("")
  syncError = $state("")
  automationErrors = $derived(
    [
      this.scanError,
      this.syncError,
      this.detection.omitted
        ? "48-source limit reached. Skipped " +
          this.detection.omitted +
          " detected apps. Exclude unused apps in Auto-detect."
        : "",
      ...(this.status?.appFaults ?? []),
    ].filter(Boolean)
  )
  devices(c: Channel) {
    return [...c.devices, ...(this.detected[this.profile.channels.indexOf(c)] ?? [])]
  }
  plugins = $state.raw<string[]>([])
  cables = $state.raw<CableStatus | null>(null)
  private cableCheck = 0
  cableOffer = $state(savedCableOffer())
  finishCableSetup = $derived(
    this.cableOffer === "finish" && this.cables?.supported && !this.cables.count
  )
  cableSetup = $state<"idle" | "working" | "restart" | "installed" | "error">("idle")
  cableMessage = $state("")
  cablePending = $derived(this.cableSetup === "working" || this.cableSetup === "restart")
  saveCableOffer(choice: CableOffer) {
    this.cableOffer = choice
    try {
      if (choice) localStorage.setItem(cableOfferKey, choice)
      else localStorage.removeItem(cableOfferKey)
    } catch {
      // Keep this session's choice if storage is unavailable.
    }
  }
  async installUsbip() {
    if (!this.cables?.installer || this.cablePending || this.locked) return
    this.cableOffer = null
    this.cableSetup = "working"
    this.cableMessage = "Connecting to GitHub…"
    const progress = new Bridge<InstallProgress>()
    progress.onmessage = (update) => {
      if (this.cableSetup !== "working") return
      this.cableMessage =
        update.step === "downloading"
          ? "Downloading USBip · " + update.percent + "%"
          : update.step === "verifying"
            ? "Checking the download and Windows signature…"
            : "Approve the Windows prompt and wait for USBip setup to finish."
    }
    try {
      const result = await invoke<"installed" | "restart">("install_usbip", { progress })
      const current = await this.checkCables(null, true)
      if (result === "restart") {
        this.saveCableOffer("finish")
        this.cableSetup = "restart"
        this.cableMessage =
          "USBip setup finished. Restart Windows when ready, then open Virtual devices to create a cable."
      } else if (current?.supported) {
        this.saveCableOffer("finish")
        this.cableSetup = "installed"
        this.cableMessage = "USBip detected. Choose a cable count in Virtual devices and select Apply."
      } else {
        this.cableSetup = "error"
        this.cableMessage =
          "Setup finished but USBip is still unavailable. Restart Windows and check availability again."
      }
      await this.refresh()
    } catch (error) {
      this.cableMessage = String(error)
      this.cableSetup = "error"
      await this.checkCables(null, true)
    }
  }
  private epoch = 0
  private received = ""
  private pending = ""
  private sending?: Promise<void>
  private syncing?: Promise<void>
  private padGeneration = 0

  // Structural edits must drain any requests that use the old row numbers.
  // Device and effect changes can keep applying fader moves while they open.
  private async editChannel(edit: { kind: string; [key: string]: unknown }, commit: () => void) {
    if (this.locked) return false
    const ticket = this.epoch
    this.error = ""
    try {
      if (this.running) {
        this.editing = true
        this.resizing = edit.kind === "add" || edit.kind === "remove"
        await this.syncing
        if (this.resizing) await this.sending
        if (ticket !== this.epoch || !this.running) return false
        await invoke("edit_channel", { edit })
        if (ticket !== this.epoch || !this.running) return false
        if (this.resizing) {
          this.received = this.pending = ""
          this.status = null
        }
      }
      commit()
      if (!this.running) void this.connect()
      return true
    } catch (e) {
      if (ticket === this.epoch) this.error = "Channel unchanged. " + String(e)
      return false
    } finally {
      this.editing = this.resizing = false
    }
  }
  addChannel(c: Channel) {
    const { level, sends, effects } = c
    return this.editChannel({ kind: "add", strip: { level, sends, effects } }, () =>
      this.profile.channels.push(c)
    )
  }
  removeChannel(index: number, close: () => void) {
    const p = this.profile
    return this.editChannel({ kind: "remove", index }, () => {
      const uid = p.channels[index].uid
      for (const rule of Object.values(p.auto.rules)) {
        if (rule.target === uid) {
          rule.target = ""
          rule.enabled = false
        }
      }
      p.channels.splice(index, 1)
      close()
    })
  }
  changeSources(index: number, devices: Device[]) {
    return this.editChannel(
      { kind: "sources", index, sources: devices.filter((d) => !this.missing(d)).map((d) => d.id) },
      () => {
        this.profile.channels[index].devices = devices
      }
    )
  }
  changeEffects(index: number, plugin: string | null, inserts?: Insert[]) {
    return this.editChannel({ kind: "effects", index, plugin, inserts: activeInserts(inserts) }, () => {
      const c = this.profile.channels[index]
      c.plugin = plugin
      c.inserts = inserts
    })
  }

  // Keep the saved layout and visible selection on the last confirmed route.
  // A slow or failed device open must not pause polling or the level controls.
  async changeOutputs(
    listen: number,
    monitor: Device | null,
    edit?: { mix: number; devices: Device[] }
  ) {
    if (this.locked) return false
    const profile = this.profile
    const ticket = this.epoch
    const mixes = profile.mixes.map((mix, i) =>
      edit?.mix === i ? { ...mix, devices: edit.devices } : mix
    )
    const next = { ...profile, listen, monitor, mixes }
    const routes = mixes.map((_, i) =>
      outputs(next, i)
        .filter((d) => !this.missing(d, true))
        .map((d) => d.id)
    )
    this.outputError = ""
    try {
      if (!mixes[listen]) throw Error("Choose a mix to monitor.")
      const all = routes.flat()
      if (new Set(all).size !== all.length)
        throw Error("That device already has an output. Remove it from its mix first.")
      if (all.length > 16) throw Error("Remove an output before adding another. The limit is 16.")
      if (this.running) {
        this.switching = true
        await invoke("set_outputs", { outputs: routes })
        if (ticket !== this.epoch || profile !== this.profile || !this.running) return false
      }
      profile.listen = listen
      profile.monitor = monitor
      if (edit) profile.mixes[edit.mix].devices = edit.devices
      if (!this.running) void this.connect()
      return true
    } catch (e) {
      if (ticket === this.epoch) this.outputError = "Output unchanged. " + String(e)
      return false
    } finally {
      this.switching = false
    }
  }

  async refresh() {
    if (this.scanning) return
    this.scanning = true
    const hadMissing = this.unavailable.length
    try {
      if (!isTauri()) throw Error("Open the HYPEWave desktop app to use audio devices.")
      this.inventory = await invoke<Inventory>("devices")
      if (
        !this.locked &&
        (!this.running || this.unavailable.length < hadMissing || this.status?.deviceFaults.length)
      ) {
        await this.connect()
      }
    } catch (e) {
      this.error = String(e)
    } finally {
      this.scanning = false
    }
  }
  missing(d: Device, output = false) {
    return !(output ? this.inventory.outputs : this.sources).some((i) => d.id === i.id)
  }
  replacement(d: Device) {
    if (!d.id.startsWith("app:") || !this.missing(d)) return
    const candidates = this.inventory.apps.filter((a) => normalize(a.name) === normalize(d.name))
    if (candidates.length !== 1) return
    const next = candidates[0]
    if (
      next.id.startsWith("app:") &&
      !this.profile.channels.some((c) => this.devices(c).some((device) => device.id === next.id))
    )
      return next
  }
  unavailable = $derived([
    ...this.profile.channels.flatMap((c) => c.devices.filter((d) => this.missing(d))),
    ...this.profile.mixes.flatMap((m) => m.devices.filter((d) => this.missing(d, true))),
    ...(this.profile.monitor && this.missing(this.profile.monitor, true) ? [this.profile.monitor] : []),
  ])
  // Normal audio lifetime follows the window. Rebuild only for a new
  // layout or cable inventory, never for a single live channel edit.
  replaceProfile(profile: Profile) {
    this.profile = profile
    // A connection already under way may have read the previous layout.
    if (this.busy) this.reconnect = true
    else void this.connect()
  }
  private release() {
    this.busy = ""
    if (this.reconnect) void this.connect()
  }
  async connect() {
    if (this.busy || !isTauri()) return
    this.reconnect = false
    const ticket = ++this.epoch
    this.busy = "Connecting audio…"
    this.running = false
    this.status = null
    this.outputError = ""
    this.error = ""
    ++this.padGeneration
    try {
      await Promise.all([this.syncing, this.sending])
      if (ticket !== this.epoch) return
      const config = plan(this.profile)
      // Keep absent device assignments in the saved profile. Never
      // substitute a default speaker or a new process with the same name.
      const available = new Set(this.sources.map((d) => d.id))
      const destinations = new Set(this.inventory.outputs.map((d) => d.id))
      for (const input of config.inputs) input.sources = input.sources.filter((id) => available.has(id))
      config.outputs = config.outputs.map((list) => list.filter((id) => destinations.has(id)))
      this.received = this.pending = JSON.stringify(config.levels)
      await invoke("start", { plan: config })
      if (ticket !== this.epoch) return
      this.running = true
      void this.poll(ticket)
    } catch (e) {
      this.error = "Audio unavailable. " + String(e)
    } finally {
      if (this.epoch === ticket) this.release()
    }
  }
  private async stop() {
    this.busy = "Stopping…"
    ++this.epoch
    try {
      await invoke("stop")
      this.running = false
      this.status = null
    } catch (e) {
      this.error = "Stop failed. Close HYPEWave to release audio. " + String(e)
    } finally {
      this.release()
    }
  }
  private async poll(ticket: number) {
    if (this.epoch !== ticket) return
    try {
      const res = await invoke<Status>("status")
      if (this.epoch !== ticket) return
      if (!res.running) throw Error(res.fault || "Audio stopped")
      this.status = res
      setTimeout(() => this.poll(ticket), document.hidden ? 300 : 40)
    } catch (e) {
      if (this.epoch !== ticket) return
      this.error = String(e)
      await this.stop()
    }
  }
  // Send only the most recent complete settings if the UI outruns native IPC.
  private flush() {
    return (this.sending ??= this.sendLevels().finally(() => {
      this.sending = undefined
    }))
  }
  private async sendLevels() {
    while (this.running && !this.busy && !this.resizing && this.received !== this.pending) {
      const next = this.pending,
        current = this.epoch
      try {
        await invoke("update", { levels: JSON.parse(next) })
      } catch (e) {
        if (current === this.epoch) {
          this.error = "Could not apply mixer changes. " + String(e)
          await this.stop()
        }
        break
      }
      if (current === this.epoch) this.received = next
    }
  }
  watch() {
    $effect(() => {
      if (
        !this.profile.auto.enabled ||
        (!this.profile.channels.some((c) => c.linked?.length) &&
          (this.profile.auto.linkedOnly ||
            !Object.values(this.profile.auto.rules).some((r) => r.enabled)))
      ) {
        this.scanError = ""
        return
      }
      let cancelled = false
      let timer: ReturnType<typeof setTimeout>
      const scan = async () => {
        if (!this.scanning) {
          try {
            const apps = await invoke<Device[]>("audio_apps")
            if (!cancelled) {
              if (JSON.stringify(this.inventory.apps) !== JSON.stringify(apps))
                this.inventory = { ...this.inventory, apps }
              this.scanError = ""
            }
          } catch (e) {
            if (!cancelled) this.scanError = String(e)
          }
        }
        if (!cancelled) timer = setTimeout(scan, 5000)
      }
      timer = setTimeout(scan, 100)
      return () => {
        cancelled = true
        clearTimeout(timer)
      }
    })
    $effect(() => {
      if (!this.running || this.busy || this.editing) return
      const routes = this.detected.map((list) => list.map((d) => d.id))
      const ticket = this.epoch
      const timer = setTimeout(() => {
        this.syncing = invoke<void>("sync_apps", { routes }).then(
          () => {
            if (this.epoch === ticket) this.syncError = ""
          },
          (e) => {
            if (this.epoch === ticket) this.syncError = "Auto-detect · " + String(e)
          }
        )
      }, 30)
      return () => clearTimeout(timer)
    })
    $effect(() => {
      const saved = JSON.stringify(this.profile, (k, v) => (k === "plugin" ? null : v))
      const save = () => {
        try {
          localStorage.setItem(key, saved)
        } catch {
          this.error = "Could not save the workspace on this computer."
        }
      }
      const timer = setTimeout(save, 200)
      window.addEventListener("pagehide", save)
      return () => {
        clearTimeout(timer)
        window.removeEventListener("pagehide", save)
      }
    })
    $effect(() => {
      if (!this.running || this.busy || this.resizing) return
      const next = JSON.stringify(levels(this.profile))
      const timer = setTimeout(() => {
        this.pending = next
        void this.flush()
      }, 8)
      return () => clearTimeout(timer)
    })
  }
  async listPlugins() {
    try {
      this.plugins = await invoke("list_plugins")
    } catch (e) {
      this.error = String(e)
    }
  }
  async checkCables(count: number | null = null, quiet = false): Promise<CableStatus | undefined> {
    if (count !== null && (this.locked || this.cablePending)) return
    const request = ++this.cableCheck
    if (count !== null) {
      this.error = ""
      this.busy = "Updating devices…"
      ++this.epoch
      this.running = false
      this.status = null
    }
    try {
      if (count !== null) await invoke("stop")
      const current = await invoke<CableStatus>("cables", { count })
      if (request === this.cableCheck) {
        this.cables = current
        if (current.count > 0 && this.cableOffer === "finish") this.saveCableOffer(null)
        if (
          (!quiet && this.cableSetup === "error" && current.supported) ||
          (this.cableSetup === "installed" && (!current.supported || current.count > 0))
        ) {
          this.cableSetup = "idle"
          this.cableMessage = ""
        }
      }
      if (count !== null) await this.refresh()
      return current
    } catch (e) {
      if (!quiet && request === this.cableCheck) this.error = String(e)
      if (count !== null) await this.checkCables()
    } finally {
      if (count !== null) {
        const issue = this.error
        this.busy = ""
        await this.connect()
        if (issue && !this.error) this.error = issue
      }
    }
  }
  async importClip() {
    try {
      const clip = await invoke<Clip | null>("pick_sound")
      if (clip) this.clips.push(clip)
    } catch (e) {
      this.error = String(e)
    }
  }
  async removeClip(id: number) {
    try {
      await invoke("remove_sound", { id })
      this.clips = this.clips.filter((c) => c.id !== id)
    } catch (e) {
      this.error = String(e)
    }
  }
  /** Whether the request reached the mixer. */
  async play(id: number | null): Promise<boolean> {
    if (id !== null && !this.profile.channels.some((c) => c.devices.some((d) => d.id === board.id))) {
      this.error = "Choose a channel for the soundboard."
      return false
    }
    if (!this.running) {
      this.error = "Audio is unavailable. Check devices and retry audio."
      return false
    }
    try {
      if (id === null) {
        this.padGeneration++
      } else {
        // A pad must never overtake a new mute or an update already in flight.
        const epoch = this.epoch,
          generation = this.padGeneration
        this.pending = JSON.stringify(levels(this.profile))
        while (this.sending || this.received !== this.pending) {
          if (!this.running || this.busy || this.resizing) return false
          await this.flush()
          if (this.epoch !== epoch || generation !== this.padGeneration) return false
          this.pending = JSON.stringify(levels(this.profile))
        }
        if (!this.running || this.busy) return false
      }
      await invoke("play_sound", { id, overlap: this.profile.overlap })
      return true
    } catch (e) {
      this.error = String(e)
      return false
    }
  }
}
export const studio = new Studio()
