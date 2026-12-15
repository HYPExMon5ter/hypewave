import { z } from "zod"
import {
  bus,
  channel,
  icons,
  template,
  pluginName,
  saveSelectedEffect,
  board,
  type Device,
  type Level,
  type Kind,
  type Profile,
  type Inventory,
  type Insert,
  type Clip,
} from "./model"

type Wave = {
  channels: {
    name: string
    device: string | null
    hardware: boolean
    level: Level
    sends: (Level | null)[]
    board: boolean
    apps: string[]
    inserts: Insert[]
  }[]
  mixes: { name: string; level: Level; outputs: { name: string; level: Level }[] }[]
  warnings: string[]
  overlap: boolean
}
export type FilePreview = { profile: unknown; wave: Wave | null; pads: Clip[] | null; overlap: boolean }
const text = z.string().max(4096),
  flag = z.boolean(),
  name = text.min(1)
const level = z.object({ gain: z.number().min(0).max(1.5), mute: flag })
const device = z.object({ id: name, name, default: flag.optional(), game: flag.optional() })
const route = z.object({
  name,
  kind: z.enum(Object.keys(icons) as [Kind, ...Kind[]]),
  level,
  devices: z.array(device).max(48),
  purpose: z.enum(["live", "vod"]).optional(),
})
const insert = z.object({
  parameters: z
    .record(
      z
        .string()
        .regex(/^(0|[1-9]\d{0,9})$/)
        .refine((s) => Number(s) <= 4294967295),
      z.number().min(0).max(1)
    )
    .refine((v) => Object.keys(v).length <= 128)
    .optional(),
  name,
  file: text,
  path: text.nullable(),
  state: z.string().max(750000).nullable(),
  reason: text.nullable(),
  bypass: flag,
})
const rule = z.object({ target: text, enabled: flag, names: text })
const eq = z.number().min(-12).max(12)
const profile = z.object({
  channels: z
    .array(
      route.extend({
        uid: name,
        sends: z.array(level.nullable()).max(5),
        effects: z.object({
          compressor: flag,
          highPass: flag,
          gate: z.number().min(-75).max(-12).nullable(),
          bass: eq,
          treble: eq,
        }),
        plugin: text.nullable(),
        inserts: z.array(insert).max(32).optional(),
        linked: z.array(name).max(1024).optional(),
        musicSource: flag.optional(),
      })
    )
    .min(1)
    .max(32),
  mixes: z.array(route).min(1).max(5),
  monitor: device.nullable(),
  listen: z.number().int().min(0).max(4),
  compact: flag,
  collapsed: flag,
  overlap: flag.optional().default(true),
  auto: z.object({
    enabled: flag,
    linkedOnly: flag.optional(),
    excluded: text,
    rules: z.object({ games: rule, browsers: rule, music: rule, voice: rule }),
  }),
})
export function portable(p: Profile) {
  const copy: Profile = JSON.parse(JSON.stringify(p))
  // Process IDs expire when an app restarts. A backup stores app names so
  // the recipient can review and reconnect them on a different computer.
  let appNames = false
  for (const c of copy.channels) {
    c.devices = c.devices.filter((device) => {
      if (!device.id.startsWith("app:")) return true
      const name = device.name.replace(/ \(\d+\)$/, "")
      c.linked ??= []
      if (!c.linked.includes(name)) c.linked.push(name)
      appNames = true
      return false
    })
    saveSelectedEffect(c)
    for (const fx of c.inserts ?? []) fx.path = null
  }
  if (appNames && !copy.auto.enabled) copy.auto.linkedOnly = true
  const { overlap, ...mixer } = copy
  return mixer
}
function kind(name: string, fallback: Kind): Kind {
  if (/mic|wave:|microphone/i.test(name)) return "mic"
  if (/game|gaming/i.test(name)) return "game"
  if (/browser|web/i.test(name)) return "browser"
  if (/music|spotify/i.test(name)) return "music"
  if (/chat|voice/i.test(name)) return "chat"
  if (/sfx|soundboard/i.test(name)) return "effects"
  if (/personal|monitor/i.test(name)) return "personal"
  if (/stream|live/i.test(name)) return "stream"
  if (/discord/i.test(name)) return "group"
  if (/system/i.test(name)) return "system"
  return fallback
}
function translate(w: Wave, inventory: Inventory, warnings: string[]): Profile {
  const p = template()
  p.auto.linkedOnly = w.channels.some((c) => c.apps.length > 0)
  const used = new Set<string>()
  const match = (list: Device[], names: (string | null)[]) => {
    for (const name of names) {
      if (!name) continue
      const result = list.filter((d) => d.name.toLowerCase() === name.toLowerCase() && !used.has(d.id))
      if (result.length === 1) {
        used.add(result[0].id)
        return result[0]
      }
    }
  }
  p.mixes = w.mixes.map((m) => {
    const b = bus(m.name, kind(m.name, "group"))
    b.level = { ...m.level }
    for (const out of m.outputs) {
      const d = match(inventory.outputs, [out.name])
      if (!d) {
        warnings.push("Choose the output for " + m.name + " · " + out.name)
        continue
      }
      if (m.outputs.length === 1) {
        b.level.gain = Math.min(1.5, b.level.gain * out.level.gain)
        b.level.mute ||= out.level.mute
      } else if (out.level.gain !== 1 || out.level.mute) {
        warnings.push("Skipped " + out.name + " because it has an independent output level.")
        continue
      }
      b.devices.push(d)
    }
    return b
  })
  p.channels = w.channels.map((c) => {
    const b = channel(
      c.name,
      c.hardware ? "mic" : kind(c.name, "other"),
      w.mixes.map(() => 0)
    )
    b.level = c.level
    b.sends = c.sends
    b.devices = c.board ? [board] : []
    b.inserts = c.inserts
    b.linked = c.apps
    if (c.hardware) {
      const mic = match(inventory.inputs, [c.name, c.device + " (" + c.name + ")", c.device])
      if (mic) b.devices.push(mic)
      else warnings.push("Choose the input for " + c.name + ".")
    }
    return b
  })
  const listener = p.mixes.findIndex((m) => m.kind === "personal" && m.devices.length)
  if (listener >= 0) {
    p.listen = listener
    p.monitor = p.mixes[listener].devices.shift() ?? null
  }
  warnings.push(...w.warnings)
  return p
}

export function prepare(data: FilePreview, inventory: Inventory, plugins: string[]) {
  const warnings: string[] = []
  if (!data.wave && !data.profile) {
    if (!data.pads) throw Error("The file contains no mixer or soundboard.")
    return { next: null, warnings }
  }
  const parsed = profile.safeParse(data.wave ? translate(data.wave, inventory, warnings) : data.profile)
  if (!parsed.success) throw Error("This mixer contains unsupported or invalid settings.")
  const next: Profile = parsed.data
  const unique = (ids: string[]) => ids.length === new Set(ids).size
  const sources = next.channels.flatMap((c) => c.devices.map((d) => d.id))
  const outputs = next.mixes.flatMap((m) => m.devices.map((d) => d.id))
  if (next.monitor) outputs.push(next.monitor.id)
  if (
    !next.mixes[next.listen] ||
    next.channels.some((c) => c.sends.length !== next.mixes.length) ||
    !unique(next.channels.map((c) => c.uid)) ||
    !unique(sources) ||
    !unique(outputs) ||
    sources.length > 48 ||
    outputs.length > 16
  )
    throw Error("This mixer has duplicate or incomplete routes.")
  for (const c of next.channels) {
    c.plugin = null
    for (const fx of c.inserts ?? []) {
      const matches = plugins.filter((path) => pluginName(path).toLowerCase() === fx.file.toLowerCase())
      fx.path = matches.length === 1 ? matches[0] : null
      if (!fx.path && !fx.reason) fx.reason = "Missing VST3"
      else if (fx.path && ["Missing VST3", "VST3 unavailable"].includes(fx.reason ?? ""))
        fx.reason = null
      if (fx.reason) warnings.push(fx.name + " · " + fx.reason)
    }
  }
  for (const [ids, devices] of [
    [sources, inventory.inputs.concat(inventory.apps)],
    [outputs, inventory.outputs],
  ] as const) {
    for (const id of ids)
      if (id !== "tone" && id !== "board" && !devices.some((d) => d.id === id))
        warnings.push("A saved source or output is offline. Reassign it in Mixer.")
  }
  if (sources.includes("tone"))
    warnings.push("Applying this layout immediately enables a continuous test tone.")
  return { next, warnings: [...new Set(warnings)] }
}
