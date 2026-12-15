import streamDeck, { SingletonAction } from "@elgato/streamdeck"
import { request } from "./agent.mjs"
import { choices, forDisplay, plan } from "./actions.mjs"

const visible = new Map()
const pending = []
let serial = Promise.resolve()
let timer

// The mixer serializes requests. Share a snapshot across all visible buttons,
// and serialize change + confirmation to avoid losing rapid relative updates.
function enqueue(fn) {
  serial = serial.then(fn).catch(() => {})
}

async function snapshot() {
  try {
    const state = await request({ action: "snapshot" })
    if (
      typeof state.running === "boolean" &&
      [state.channels, state.mixes, state.pads].every(Array.isArray)
    ) {
      return state
    }
  } catch {}
  return null
}

function schedule(ms) {
  clearTimeout(timer)
  if (!visible.size) return
  timer = setTimeout(
    () =>
      enqueue(async () => {
        if (!visible.size) return
        const state = await snapshot()
        try {
          await paint(state)
        } finally {
          schedule(state ? 1500 : 4000)
        }
      }),
    ms
  )
}

async function paint(state) {
  const draws = []
  for (const item of visible.values()) {
    const { action, kind, settings } = item
    const { label, value, indicator = 0 } = forDisplay(kind, settings, state, action.isDial())
    const short = Array.from(label.replace(/\s+/g, " "))
      .slice(0, action.isDial() ? 16 : 9)
      .join("")
    const title = short + "\n" + value
    if (item.last === title && item.indicator === indicator) continue
    item.last = title
    item.indicator = indicator
    draws.push(
      action.isDial() ? action.setFeedback({ title: short, value, indicator }) : action.setTitle(title)
    )
  }
  await Promise.all(draws)
}

async function apply(job) {
  const { item, gesture, created } = job
  const { action, kind } = item
  if (visible.get(action.id) !== item) return
  const state = await snapshot()
  try {
    if (visible.get(action.id) !== item) return
    // Don't fire delayed pads or adjust a newly selected target after a stall.
    if (!state?.running || state.busy || Date.now() - created > 1200) throw Error("Unavailable")
    const { order } = plan(kind, item.settings, state, gesture, job.ticks)
    if (gesture === "rotate" && job.ticks === 0) return
    const reply = await request(order)
    if (order.action === "pad") {
      if (reply?.queued !== true) throw Error("Not queued")
      if (visible.get(action.id) === item) await action.showOk()
    } else {
      if (reply?.accepted !== true || reply.action !== order.action) throw Error("Unconfirmed")
      await paint(await snapshot())
    }
  } catch {
    // Failed or missing acknowledgements are never replayed.
    if (visible.get(action.id) === item) await action.showAlert()
    schedule(100)
  }
}

function trigger({ action }, gesture, ticks = 0) {
  const item = visible.get(action.id)
  if (!item) return
  const last = pending.at(-1)
  if (gesture === "rotate" && last?.gesture === gesture && last.item === item) {
    last.ticks += ticks
    return
  }
  if (pending.length >= 20) return action.showAlert()
  pending.push({ item, gesture, ticks, created: Date.now() })
  enqueue(() => apply(pending.shift()))
}

function sendChoices({ action }) {
  enqueue(async () => {
    const state = await snapshot()
    if (streamDeck.ui.action?.id === action.id) {
      await streamDeck.ui.sendToPropertyInspector(
        state ? { type: "list", ...choices(state) } : { type: "offline" }
      )
    }
  })
}

class MixerAction extends SingletonAction {
  constructor(kind) {
    super()
    this.kind = kind
    this.manifestId = "app.hypewave.mixer." + kind
  }
  onWillAppear({ action, payload }) {
    visible.set(action.id, { action, kind: this.kind, settings: payload.settings ?? {} })
    schedule(20)
  }
  onDidReceiveSettings(ev) {
    this.onWillAppear(ev)
  }
  onWillDisappear({ action }) {
    visible.delete(action.id)
    if (!visible.size) clearTimeout(timer)
  }
  onKeyDown(ev) {
    return trigger(ev, "key")
  }
  onDialRotate(ev) {
    if (Number.isSafeInteger(ev.payload.ticks) && ev.payload.ticks !== 0)
      return trigger(ev, "rotate", ev.payload.ticks)
  }
  onDialDown(ev) {
    return trigger(ev, "toggle")
  }
  onTouchTap(ev) {
    return trigger(ev, "toggle")
  }
  onPropertyInspectorDidAppear(ev) {
    sendChoices(ev)
  }
  onSendToPlugin(ev) {
    if (ev.payload?.type === "refresh") sendChoices(ev)
  }
}
for (const kind of ["level", "route", "effect", "pad", "stop"]) {
  streamDeck.actions.registerAction(new MixerAction(kind))
}
await streamDeck.connect()
