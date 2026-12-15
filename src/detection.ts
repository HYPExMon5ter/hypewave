import { outputs, type Channel, type Device, type Profile } from "./model"

export const categories = {
  games: {
    title: "Games",
    kind: "game",
    match: /\b(games?|gaming|gameplay)\b/i,
    examples: "Minecraft, Fortnite, Steam library",
    apps: [
      "minecraft",
      "minecraft.windows",
      "fortniteclient-win64-shipping",
      "valorant-win64-shipping",
      "league of legends",
      "cs2",
      "dota2",
      "overwatch",
      "rocketleague",
      "robloxplayerbeta",
      "gta5",
      "gta5_enhanced",
      "destiny2",
      "eldenring",
      "r5apex",
      "cod",
      "wow",
      "bg3",
      "rainbowsix",
      "phasmophobia",
      "terraria",
      "stardew valley",
      "rustclient",
      "deadbydaylight-win64-shipping",
    ],
  },
  browsers: {
    title: "Browsers",
    kind: "browser",
    match: /\b(browsers?|web|internet)\b/i,
    examples: "Chrome, Edge, Firefox, Safari",
    apps: [
      "chrome",
      "google chrome",
      "msedge",
      "microsoft edge",
      "firefox",
      "firefox-bin",
      "chromium",
      "brave",
      "brave browser",
      "safari",
      "opera",
      "opera gx",
      "vivaldi",
      "arc",
      "zen",
      "librewolf",
      "waterfox",
      "webkit.webcontent",
    ],
  },
  music: {
    title: "Music",
    kind: "music",
    match: /\b(music|songs?|media)\b/i,
    examples: "Spotify, Apple Music, VLC",
    apps: [
      "spotify",
      "music",
      "applemusic",
      "apple music",
      "itunes",
      "tidal",
      "deezer",
      "foobar2000",
      "vlc",
      "winamp",
      "rhythmbox",
      "audacious",
      "youtube music",
      "amazon music",
    ],
  },
  voice: {
    title: "Voice chat",
    kind: "chat",
    match: /\b(voice|chat|calls?|voip|comms)\b/i,
    examples: "Discord, Teams, Zoom, TeamSpeak",
    apps: [
      "discord",
      "discordptb",
      "discordcanary",
      "teams",
      "ms-teams",
      "microsoft teams",
      "zoom",
      "zoom.us",
      "slack",
      "teamspeak",
      "ts3client_win64",
      "mumble",
      "element",
    ],
  },
} as const
export type Category = keyof typeof categories
export type Rule = { enabled: boolean; target: string; names: string }
export type Auto = {
  enabled: boolean
  rules: Record<Category, Rule>
  excluded: string
  linkedOnly?: boolean
}
export const groups = Object.keys(categories) as Category[]
export function initialAuto(): Auto {
  return {
    enabled: false,
    excluded: "",
    rules: Object.fromEntries(
      groups.map((g) => [g, { enabled: true, target: "", names: "" }])
    ) as Record<Category, Rule>,
  }
}
export const normalize = (value: string) =>
  value
    .trim()
    .toLowerCase()
    .replace(/ \(\d+\)$/, "")
    .replace(/\.exe$/, "")
const names = (value: string) => value.split(/[,\n]/).map(normalize).filter(Boolean)
export function target(p: Profile, g: Category): Channel | undefined {
  const rule = p.auto.rules[g],
    def = categories[g]
  if (rule.target) return p.channels.find((c) => c.uid === rule.target)
  // Never infer a microphone or soundboard as the target of an app tap.
  // An output is a hint only if the channel feeds that destination exclusively.
  const named = (s: string) => def.match.test(s.replace(/[_-]/g, " "))
  const eligible = p.channels.filter(
    (c) => c.kind !== "mic" && !c.devices.some((d) => d.id === "board" || d.id === "tone")
  )
  const mixes = p.mixes.flatMap((m, i) =>
    named(m.name) || outputs(p, i).some((d) => named(d.name)) ? [i] : []
  )
  const connected = eligible.filter(
    (c) =>
      c.devices.every((d) => d.id.startsWith("app:")) &&
      mixes.some((i) => c.sends[i]) &&
      c.sends.every((v, i) => !v || mixes.includes(i))
  )
  if (connected.length === 1) return connected[0]
  const same = eligible.filter((c) => named(c.name))
  if (same.length > 0) return same.length === 1 ? same[0] : undefined
  const kind = eligible.filter((c) => c.kind === def.kind)
  return kind.length === 1 ? kind[0] : undefined
}
export function detect(p: Profile, apps: Device[]) {
  const matches: Device[][] = p.channels.map(() => [])
  if (!p.auto.enabled) return { matches, omitted: 0 }
  const manual = new Set(p.channels.flatMap((c) => c.devices.map((d) => d.id)))
  const blocked = new Set(names(p.auto.excluded))
  const rules = groups.map((g) => {
    const selected = target(p, g)
    return {
      g,
      index: selected ? p.channels.indexOf(selected) : -1,
      names: names(p.auto.rules[g].names),
    }
  })
  for (const app of apps) {
    const name = normalize(app.name)
    if (!app.id.startsWith("app:") || manual.has(app.id) || blocked.has(name)) continue
    const linked = p.channels.findIndex((c) => c.linked?.some((n) => normalize(n) === name))
    if (linked >= 0) {
      const category = groups.find((g) => categories[g].kind === p.channels[linked].kind)
      if (!category || p.auto.rules[category].enabled) matches[linked].push(app)
      continue
    }
    if (p.auto.linkedOnly) continue
    const rule =
      rules.find((r) => r.names.includes(name)) ??
      rules.find((r) => (categories[r.g].apps as readonly string[]).includes(name)) ??
      (app.game ? rules.find((r) => r.g === "games") : undefined)
    if (rule && rule.index >= 0 && p.auto.rules[rule.g].enabled) matches[rule.index].push(app)
  }
  // Manual inputs win. Limit only newly detected sources, so one extra app
  // cannot invalidate the native graph and take down an unrelated broadcast.
  let room = Math.max(0, 48 - manual.size)
  let omitted = 0
  for (const group of matches) {
    if (group.length > room) {
      omitted += group.length - room
      group.length = room
    }
    room -= group.length
  }
  return { matches, omitted }
}
