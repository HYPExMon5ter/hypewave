import { bus, channel, template, type Profile, type Device } from "./model"

export const wizardKey = "hypewave.setup.v1"
const offerKey = "hypewave.waveLinkOffer.v1"
export function answered() {
  try {
    return !!localStorage.getItem(offerKey)
  } catch {
    return false
  }
}
export function answeredNow() {
  try {
    localStorage.setItem(offerKey, "done")
  } catch {
    /* Storage is optional. */
  }
}
export function firstLaunch() {
  try {
    return !localStorage.getItem(wizardKey)
  } catch {
    return false
  }
}
export function markSeen() {
  try {
    localStorage.setItem(wizardKey, "seen")
  } catch {
    /* Storage is optional. */
  }
}

export const options = {
  everyday: {
    title: "Everyday audio",
    description: "Adjust apps, calls and headphones separately.",
    kind: "personal",
  },
  stream: {
    title: "Stream on Twitch",
    description: "Hear your music live and keep it off the saved replay.",
    kind: "stream",
  },
  pads: {
    title: "Just the soundboard",
    description: "Play short clips locally or send them to a call.",
    kind: "effects",
  },
} as const
export type Mode = keyof typeof options
export const apps = ["OBS Studio", "Streamlabs Desktop", "Meld Studio"] as const
export type BroadcastApp = (typeof apps)[number]
export type Selection = {
  mic: Device | null
  game: Device | null
  music: Device | null
  monitor: Device | null
  live: Device | null
  vod: Device | null
}

export function preset(mode: Mode, d: Selection): Profile {
  const result = template()
  const live = bus("Live Mix", "stream"),
    vod = bus("VOD Mix", "video")
  const personal = bus("Personal Mix", "personal"),
    call = bus("Call Mix", "group")
  if (mode === "stream") {
    result.mixes = [personal, live, vod]
    result.channels = [
      channel("Microphone", "mic", [0, 1, 1]),
      channel("Game", "game", [0.85, 0.8, 0.8]),
      channel("Voice chat", "chat", [0.9, 0.8, 0.8]),
      channel("Music", "music", [0.55, 0.35, 0]),
      channel("SFX", "effects", [0.7, 0.6, 0.6]),
      channel("Browser", "browser", [0.8, 0, 0]),
      channel("System", "system", [0.8, 0, 0]),
    ]
    live.purpose = "live"
    vod.purpose = "vod"
    if (d.live) live.devices = [d.live]
    if (d.vod) vod.devices = [d.vod]
  } else {
    result.mixes = [personal, call]
    result.channels =
      mode === "pads"
        ? [channel("SFX", "effects", [0.65, 0.55])]
        : [
            channel("Microphone", "mic", [0, 1]),
            channel("System", "system", [1, 0]),
            channel("Voice chat", "chat", [1, 0]),
            channel("Browser", "browser", [0.8, 0]),
            channel("Music", "music", [0.7, 0]),
            channel("Game", "game", [0.85, 0]),
            channel("SFX", "effects", [0.65, 0.55]),
          ]
    if (d.live) call.devices = [d.live]
  }
  for (const c of result.channels) {
    if (c.kind === "music") c.musicSource = true
    if (c.kind === "mic" || c.kind === "game" || c.kind === "music") {
      const source = d[c.kind]
      if (source) c.devices = [source]
    }
  }
  result.monitor = d.monitor
  return result
}
export function streamCheck(p: Profile) {
  const live = p.mixes.findIndex((m) => m.purpose === "live")
  const vod = p.mixes.findIndex((m) => m.purpose === "vod")
  const music = p.channels.filter(
    (c) => c.musicSource || c.kind === "music" || /\bmusic\b/i.test(c.name)
  )
  const included = music.filter((c) => c.sends[vod] != null)
  return { live, vod, included, music }
}
