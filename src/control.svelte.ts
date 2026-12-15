import { Channel as Bridge, invoke } from "@tauri-apps/api/core"
import { studio as s } from "./studio.svelte"
import { level, outputs, pluginName, saveSelectedEffect, type Level } from "./model"

// The native tagged enum rejects unknown fields and type mismatches before
// forwarding requests. These guards enforce limits against the current mixer.
type Order = {
  action: string
  channel: string
  mix: string
  connected: boolean | null
  gain: number | null
  mute: boolean | null
  gate: number | null
  bass: number | null
  treble: number | null
  high_pass: boolean | null
  compressor: boolean | null
  source: string
  output: string
  attach: boolean
  parameter: number
  value: number
  slot: number
  name: string | null
}
type Request = { id: string; order: Order; expires: number }
type Parameter = {
  id: number
  name: string
  unit: string
  default: number
  steps: number
  readOnly: boolean
}
const pref = "hypewave.localControl.v1"
function unique<T extends { name: string }>(rows: T[], name: string): T {
  const matches = rows.filter((r) => r.name === name)
  if (matches.length !== 1) throw Error("Use an exact, unique name from the current mixer.")
  return matches[0]
}
function within(value: number, min: number, max: number) {
  if (!Number.isFinite(value) || value < min || value > max)
    throw Error("Expected a value between " + min + " and " + max + ".")
  return value
}
function adjust(old: Level, o: Order): Level {
  return { gain: o.gain == null ? old.gain : within(o.gain, 0, 1.5), mute: o.mute ?? old.mute }
}

function snapshot() {
  const p = s.profile
  return {
    running: s.running,
    busy: s.busy,
    dropped: s.status?.dropped ?? 0,
    underruns: s.status?.underruns ?? 0,
    glitches: s.status?.glitches ?? 0,
    faults: {
      mixer: s.error ? "Review the mixer warning in HYPEWave." : null,
      devices: s.status?.deviceFaults ?? [],
      apps: s.automationErrors,
      plugins: s.status?.pluginFaults ?? [],
    },
    channels: p.channels.map((c) => ({
      name: c.name,
      level: c.level,
      effects: c.effects,
      sources: c.devices.map((d) => d.name),
      detected: s.detected[p.channels.indexOf(c)]?.map((d) => d.name),
      sends: c.sends.map((v, i) => ({ mix: p.mixes[i].name, level: v })),
      plugins: [
        ...(c.inserts ?? []).map((f, i) => ({
          slot: i + 1,
          name: f.name,
          bypassed: f.bypass,
          unavailable: f.reason,
          overrides: f.parameters,
        })),
        ...(c.plugin
          ? [{ slot: (c.inserts?.length ?? 0) + 1, name: pluginName(c.plugin), bypassed: false }]
          : []),
      ],
    })),
    mixes: p.mixes.map((m, i) => ({
      name: m.name,
      level: m.level,
      outputs: outputs(p, i).map((d) => d.name),
    })),
    inputs: s.sources.map((d) => d.name),
    outputs: s.inventory.outputs.map((d) => d.name),
    pads: s.clips.map((c) => c.name),
  }
}

async function apply(o: Order, stillValid: () => boolean) {
  if (o.action === "snapshot") return snapshot()
  if (s.locked || document.querySelector("dialog"))
    throw Error("Close dialogs and wait for the mixer to finish its current action.")
  const p = s.profile
  const channel = () => unique(p.channels, o.channel)
  const mix = () => unique(p.mixes, o.mix)
  switch (o.action) {
    case "route": {
      const c = channel(),
        i = p.mixes.indexOf(mix()),
        old = c.sends[i]
      if (o.connected === false) {
        if (o.gain != null || o.mute != null) throw Error("A disconnected send has no gain or mute.")
        c.sends[i] = null
      } else {
        if (!old && !o.connected) throw Error("Set connected to true to create this send.")
        c.sends[i] = adjust(old ?? level(), o)
      }
      break
    }
    case "channel": {
      const c = channel()
      c.level = adjust(c.level, o)
      break
    }
    case "mix": {
      const m = mix()
      m.level = adjust(m.level, o)
      break
    }
    case "effects": {
      const c = channel(),
        fx = { ...c.effects }
      if (o.bass != null) fx.bass = within(o.bass, -12, 12)
      if (o.treble != null) fx.treble = within(o.treble, -12, 12)
      if (o.gate != null) fx.gate = o.gate === 0 ? null : within(o.gate, -75, -12)
      fx.highPass = o.high_pass ?? fx.highPass
      fx.compressor = o.compressor ?? fx.compressor
      c.effects = fx
      break
    }
    case "source":
    case "output": {
      const output = o.action === "output"
      const item = output ? mix() : channel()
      const name = output ? o.output : o.source
      let devices
      if (!o.attach) {
        const old = unique(item.devices, name)
        devices = item.devices.filter((d) => d.id !== old.id)
      } else {
        const device = unique(output ? s.inventory.outputs : s.sources, name)
        if (item.devices.some((d) => d.id === device.id)) break
        const used = output
          ? p.mixes.flatMap((_, i) => outputs(p, i))
          : p.channels.flatMap((c) => c.devices)
        if (used.some((x) => x.id === device.id)) throw Error("That device is already in use.")
        if (used.length >= (output ? 16 : 48)) throw Error("Device limit reached.")
        devices = [...item.devices, device]
      }
      const applied = output
        ? await s.changeOutputs(p.listen, p.monitor, { mix: p.mixes.indexOf(item), devices })
        : await s.changeSources(p.channels.indexOf(channel()), devices)
      if (!applied)
        throw Error((output ? s.outputError : s.error) || "Mixer changed during the request.")
      break
    }
    case "plugin_parameters":
    case "set_parameter": {
      const c = channel()
      const assigned = c.inserts?.[o.slot - 1]
      const path = assigned?.path ?? (o.slot === (c.inserts?.length ?? 0) + 1 ? c.plugin : null)
      if (!path || assigned?.reason || assigned?.bypass)
        throw Error("Choose an installed, enabled effect on this channel first.")
      const parameters = await invoke<Parameter[]>("plugin_parameters", { path })
      if (
        s.locked ||
        !stillValid() ||
        document.querySelector("dialog") ||
        s.profile !== p ||
        !p.channels.includes(c) ||
        assigned !== c.inserts?.[o.slot - 1] ||
        (assigned ? assigned.path : c.plugin) !== path
      )
        throw Error("The request expired or the mixer changed.")
      if (o.action === "plugin_parameters") return { parameters, overrides: assigned?.parameters ?? {} }
      const param = parameters.find((f) => f.id === o.parameter)
      if (!param || param.readOnly) throw Error("Use a writable parameter ID from plugin_parameters.")
      const next = { ...assigned?.parameters, [o.parameter]: within(o.value, 0, 1) }
      if (Object.keys(next).length > 128) throw Error("At most 128 overrides per insert.")
      const draft = { ...c }
      if (assigned)
        draft.inserts = c.inserts?.map((f) => (f === assigned ? { ...f, parameters: next } : f))
      else saveSelectedEffect(draft, next)
      if (!(await s.changeEffects(p.channels.indexOf(c), draft.plugin, draft.inserts)))
        throw Error(s.error || "The mixer changed during the request.")
      return { applied: s.running, savedForNextStart: true, parameter: o.parameter, value: o.value }
    }
    case "pad": {
      s.error = ""
      if (!(await s.play(o.name === null ? null : unique(s.clips, o.name).id)))
        throw Error(s.error || "The mixer changed before the sound could play.")
      return { queued: true }
    }
    default:
      throw Error("Unknown mixer command.")
  }
  return { accepted: true, action: o.action }
}

class AgentControl {
  enabled = $state(false)
  pending = $state(false)
  error = $state("")
  #generation = 0
  #channel: Bridge<Request> | undefined
  async toggle(on: boolean) {
    if (this.pending) return
    this.pending = true
    this.error = ""
    this.enabled = false
    const generation = ++this.#generation
    try {
      const channel = this.#channel ?? new Bridge<Request>()
      channel.onmessage = async (request) => {
        const valid = () =>
          this.enabled && generation === this.#generation && Date.now() < request.expires
        if (!valid()) return
        let result: unknown
        try {
          result = await apply(request.order, valid)
        } catch (error) {
          result = { error: error instanceof Error ? error.message : String(error) }
        }
        if (valid()) await invoke("agent_reply", { id: request.id, result }).catch(() => {})
      }
      await invoke("agent_access", { enabled: on, channel })
      this.enabled = on
      this.#channel = on ? channel : undefined
      localStorage.setItem(pref, on ? "on" : "off")
    } catch (error) {
      this.error = String(error)
    } finally {
      this.pending = false
    }
  }
  restore() {
    try {
      if (localStorage.getItem(pref) === "on") void this.toggle(true)
    } catch {
      /* Disabled without local preferences. */
    }
  }
}
export const agent = new AgentControl()
