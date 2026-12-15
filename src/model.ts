import {
  Mic,
  Monitor,
  Gamepad2,
  MessageCircleMore,
  PanelsTopLeft,
  AudioLines,
  Music2,
  Radio,
  Headphones,
  UsersRound,
  Speech,
  TvMinimalPlay,
  Cable,
  Volume2,
  AudioWaveform,
  Disc3,
} from "@lucide/svelte"

import { initialAuto, type Auto } from "./detection"

export const colors = {
  mic: "#f2f4f7",
  system: "#419afa",
  game: "#ff5a65",
  chat: "#ffc948",
  browser: "#ac82ff",
  effects: "#ff9646",
  music: "#ff62b0",
  stream: "#56dcbc",
  personal: "#75caff",
  group: "#f5f6f8",
  voice: "#ffc948",
  video: "#ee7461",
  cable: "#71d2fa",
  speaker: "#49daa5",
  synth: "#ac93fd",
  other: "#9aabba",
}
export const icons = {
  mic: Mic,
  system: Monitor,
  game: Gamepad2,
  chat: MessageCircleMore,
  browser: PanelsTopLeft,
  effects: AudioLines,
  music: Music2,
  stream: Radio,
  personal: Headphones,
  group: UsersRound,
  voice: Speech,
  video: TvMinimalPlay,
  cable: Cable,
  speaker: Volume2,
  synth: AudioWaveform,
  other: Disc3,
}
export type Kind = keyof typeof icons
export type Device = { id: string; name: string; default?: boolean; game?: boolean }
export type Inventory = { inputs: Device[]; apps: Device[]; outputs: Device[]; warnings: string[] }
export type Peak = [number, number]
export type Status = {
  running: boolean
  fault: string | null
  peaks: { channels: Peak[]; mixes: Peak[] }
  dropped: number
  underruns: number
  glitches: number
  clips: number[]
  pluginFaults: (string | null)[]
  pluginActivity?: ("waiting" | "changed" | "unchanged" | "bypassed")[][]
  appFaults: string[]
  deviceFaults: string[]
}
export type Clip = { id: number; name: string; seconds: number }
export type CableStatus = {
  supported: boolean
  message: string
  count: number
  installer?: { version: string; architecture: string; bytes: number }
}
export type Level = { gain: number; mute: boolean }
export type Effects = {
  highPass: boolean
  compressor: boolean
  gate: number | null
  bass: number
  treble: number
}
export type Bus = { name: string; kind: Kind; level: Level; devices: Device[]; purpose?: "live" | "vod" }
export type Insert = {
  parameters?: Record<number, number>
  name: string
  file: string
  path: string | null
  state: string | null
  bypass: boolean
  reason: string | null
}
export type Channel = Bus & {
  uid: string
  sends: (Level | null)[]
  effects: Effects
  plugin: string | null
  inserts?: Insert[]
  linked?: string[]
  musicSource?: boolean
}
export type Profile = {
  channels: Channel[]
  mixes: Bus[]
  monitor: Device | null
  listen: number
  compact: boolean
  collapsed: boolean
  overlap: boolean
  auto: Auto
}
export const pluginName = (path: string) => path.split(/[\\/]/).pop() || ""

// The selector auditions a plugin for one session. Pin it when explicitly
// saved, when the first override is applied, or on the copy used for export.
export function saveSelectedEffect(c: Channel, parameters?: Insert["parameters"]) {
  if (!c.plugin) return
  const file = pluginName(c.plugin)
  const fx: Insert = {
    name: file,
    file,
    path: c.plugin,
    state: null,
    bypass: false,
    reason: null,
    parameters,
  }
  c.inserts = [...(c.inserts ?? []), fx]
  c.plugin = null
}
export const board: Device = { id: "board", name: "Soundboard" }
export const tone: Device = { id: "tone", name: "Test tone · 440 Hz" }
export const level = (gain = 1): Level => ({ gain, mute: false })
export const neutral = (): Effects => ({
  highPass: false,
  compressor: false,
  gate: null,
  bass: 0,
  treble: 0,
})
export const bus = (name: string, kind: Kind): Bus => ({ name, kind, level: level(), devices: [] })
export const channel = (name: string, kind: Kind, gains: number[]): Channel => ({
  ...bus(name, kind),
  uid: crypto.getRandomValues(new Uint32Array(3)).join("-"),
  sends: gains.map((g) => (g ? level(g) : null)),
  plugin: null,
  effects: neutral(),
  devices: kind === "effects" ? [board] : [],
})
export function template(): Profile {
  return {
    mixes: [
      bus("Personal Mix", "personal"),
      bus("Discord Mix", "group"),
      bus("Stream Mix", "stream"),
      bus("Chat Mix", "voice"),
    ],
    channels: [
      channel("Microphone", "mic", [0, 1, 1, 1]),
      channel("System", "system", [1, 0, 0.8, 0]),
      channel("Game", "game", [0.9, 0, 0.7, 0]),
      channel("Voice chat", "chat", [1, 0, 0.8, 0]),
      channel("Browser", "browser", [0.8, 0, 0.5, 0]),
      channel("SFX", "effects", [0.7, 0.5, 0.6, 0]),
      channel("Music", "music", [0.7, 0, 0.35, 0]),
    ],
    listen: 0,
    monitor: null,
    compact: false,
    collapsed: false,
    overlap: true,
    auto: initialAuto(),
  }
}
export const key = "hypewave.workspace.v1"
export function restore(): Profile {
  try {
    const raw = localStorage.getItem(key)
    if (raw) {
      const p: Profile = JSON.parse(raw)
      const valid = (b: Bus) =>
        Object.hasOwn(icons, b.kind) &&
        typeof b.name === "string" &&
        Array.isArray(b.devices) &&
        typeof b.level.gain === "number"
      if (
        p.auto?.rules &&
        p.mixes.length >= 1 &&
        p.mixes.length <= 5 &&
        p.mixes[p.listen] &&
        p.mixes.every(valid) &&
        p.channels.length >= 1 &&
        p.channels.length <= 32 &&
        p.channels.every((c) => valid(c) && c.sends.length === p.mixes.length && c.effects)
      ) {
        for (const c of p.channels) c.plugin = null
        return p
      }
    }
  } catch {
    /* An unreadable profile must never prevent startup. */
  }
  return template()
}
export function levels(p: Profile) {
  return {
    channels: p.channels.map(({ level, sends, effects }) => ({ level, sends, effects })),
    masters: p.mixes.map((m) => m.level),
  }
}
export function outputs(p: Profile, i: number) {
  const out = p.mixes[i].devices
  return i === p.listen && p.monitor ? [...out, p.monitor] : out
}
export function activeInserts(inserts: Insert[] = []) {
  return inserts
    .filter((f) => !f.bypass && !f.reason && f.path)
    .map(({ path, state, parameters }) => ({ path, state, parameters }))
}
export function plan(p: Profile) {
  return {
    inputs: p.channels.map((c) => ({
      sources: c.devices.map((d) => d.id),
      plugin: c.plugin,
      ...(c.inserts?.length ? { inserts: activeInserts(c.inserts) } : {}),
    })),
    outputs: p.mixes.map((_, i) => outputs(p, i).map((d) => d.id)),
    levels: levels(p),
  }
}
export function meter(value: number) {
  return Math.min(100, Math.max(0, ((60 + 20 * Math.log10(value || 1e-4)) * 100) / 60))
}
export function db(gain: number) {
  return gain === 0 ? "−∞ dB" : (gain > 1 ? "+" : "") + (20 * Math.log10(gain)).toFixed(1) + " dB"
}
