// Names are data, never code. Only these operations can be built from a profile.
function find(rows, name, field = "name") {
  if (!name || typeof name !== "string" || !name.trim()) throw Error("Choose")
  const key = name.trim().replace(/[A-Z]/g, (c) => c.toLowerCase())
  const matches = rows.filter((item) => item[field].replace(/[A-Z]/g, (c) => c.toLowerCase()) === key)
  if (matches.length !== 1) throw Error(matches.length ? "Duplicate" : "Missing")
  return matches[0]
}

function number(value, low, high) {
  if (!Number.isFinite(value) || value < low || value > high) throw Error("Choose")
  return value
}

export function choices(snapshot) {
  return {
    channels: snapshot.channels.map((c) => c.name),
    mixes: snapshot.mixes.map((m) => m.name),
    pads: snapshot.pads,
  }
}

export function plan(kind, settings, snapshot, gesture = "key", ticks = 0) {
  const { channels, mixes, pads } = snapshot
  if (kind === "stop") return { label: "Stop all", value: "Sounds", order: { action: "pad" } }
  if (kind === "pad") {
    const { name } = find(
      pads.map((name) => ({ name })),
      settings.name
    )
    return { label: name, value: "Play", order: { action: "pad", name } }
  }
  if (kind === "effect") {
    const { name: channel, effects } = find(channels, settings.channel)
    const field = settings.effect ?? "compressor"
    if (!["high_pass", "compressor"].includes(field)) throw Error("Choose")
    const on = field === "high_pass" ? effects.highPass : effects.compressor
    if (typeof on !== "boolean") throw Error("Missing")
    return {
      label: channel,
      value: (field === "high_pass" ? "HPF" : "Comp") + (on ? " On" : " Off"),
      order: { action: "effects", channel, [field]: !on },
    }
  }
  if (kind !== "route" && kind !== "level") throw Error("Choose")
  const target = kind === "route" ? "route" : (settings.target ?? "channel")
  let label, level, order
  if (target === "route") {
    const c = find(channels, settings.channel)
    const m = find(mixes, settings.mix)
    level = find(c.sends, m.name, "mix").level
    label = Array.from(m.name).slice(0, 3).join("") + "·" + c.name
    order = { action: "route", channel: c.name, mix: m.name }
    if (kind === "route") {
      return { label, value: level ? "Linked" : "Unlinked", order: { ...order, connected: !level } }
    }
    if (!level) throw Error("Unlinked")
  } else if (target === "channel" || target === "mix") {
    const item = find(target === "channel" ? channels : mixes, settings[target])
    level = item.level
    label = item.name
    order = { action: target, [target]: item.name }
  } else {
    throw Error("Choose")
  }
  const gain = number(level?.gain, 0, 1.5)
  if (typeof level.mute !== "boolean") throw Error("Missing")
  const op = gesture === "key" ? (settings.op ?? "toggle") : gesture
  switch (op) {
    case "toggle":
      order.mute = !level.mute
      break
    case "mute":
      order.mute = true
      break
    case "unmute":
      order.mute = false
      break
    case "set":
      order.gain = number(settings.percent ?? 100, 0, 150) / 100
      break
    case "up":
    case "down":
    case "rotate": {
      const delta = op === "rotate" ? number(ticks, -2048, 2048) : op === "up" ? 1 : -1
      const step = number(settings.step ?? (op === "rotate" ? 2 : 5), 1, 25)
      order.gain = Math.min(150, Math.max(0, Math.round(100 * gain) + delta * step)) / 100
      break
    }
    default:
      throw Error("Choose")
  }
  const symbol = gesture !== "key" ? "" : ({ up: "+", down: "−", set: "=" }[op] ?? "")
  return {
    label,
    value: symbol + (level.mute ? "Mute" : Math.round(gain * 100) + "%"),
    indicator: level.mute ? 0 : Math.round((gain / 1.5) * 100),
    order,
  }
}

export function forDisplay(kind, settings, snapshot, isDial) {
  if (!snapshot?.running) return { label: "HYPE", value: snapshot ? "Stopped" : "Offline" }
  try {
    return plan(kind, settings, snapshot, isDial ? "toggle" : "key")
  } catch (e) {
    return {
      label: "HYPE",
      value: ["Duplicate", "Missing", "Choose", "Unlinked"].includes(e.message) ? e.message : "Check",
    }
  }
}
