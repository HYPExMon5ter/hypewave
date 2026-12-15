// Exercise the installed inspector script against a tiny simulated DOM and
// Stream Deck registration callback. No browser, account or hardware needed.
import assert from "node:assert/strict"
import { test } from "node:test"

class Element {
  children = []
  options = []
  append(...children) {
    this.children.push(...children)
  }
  add(option) {
    this.options.push(option)
  }
  replaceChildren() {
    this.children = []
  }
  click() {
    this.onclick()
  }
  reportValidity() {
    return this.type !== "number" || (this.value >= this.min && this.value <= this.max)
  }
  get valueAsNumber() {
    return Number(this.value)
  }
}

function inspector(action, settings = {}, controller = "Keypad") {
  const controls = new Element()
  const status = new Element()
  const refresh = new Element()
  const messages = []
  let socket
  globalThis.window = {}
  globalThis.document = {
    querySelector: (id) => ({ "#controls": controls, "#refresh": refresh, "#status": status })[id],
    createElement: () => new Element(),
  }
  globalThis.Option = class {
    constructor(text, value) {
      this.text = text
      this.value = value
    }
  }
  globalThis.WebSocket = class {
    readyState = 1
    constructor(url) {
      assert.equal(url, "ws://127.0.0.1:9000")
      socket = this
    }
    send(value) {
      messages.push(JSON.parse(value))
    }
  }
  return import("../app.hypewave.mixer.sdPlugin/ui/settings.js?case=" + controller + action).then(() => {
    window.connectElgatoStreamDeckSocket(
      "9000",
      "inspector",
      "registerPropertyInspector",
      "{}",
      JSON.stringify({ action: "app.hypewave.mixer." + action, payload: { settings, controller } })
    )
    socket.onopen()
    assert.deepEqual(messages[0], { event: "registerPropertyInspector", uuid: "inspector" })
    assert.equal(messages[1].event, "sendToPlugin")
    const field = (name) =>
      controls.children.map((label) => label.children[1]).find((element) => element.name === name)
    return {
      status,
      messages,
      field,
      change(name, value) {
        const input = field(name)
        input.value = value
        input.onchange()
      },
      receive(payload) {
        socket.onmessage({ data: JSON.stringify({ event: "sendToPropertyInspector", payload }) })
      },
    }
  })
}

test("inspector loads mixer names and persists only deliberate selections", async () => {
  const ui = await inspector("level", { channel: "Old mic" })
  ui.receive({ type: "list", channels: ["Music", "Microphone"], mixes: ["Live"] })
  assert.equal(ui.field("channel").options.at(-1).text, "Unavailable · Old mic")
  assert.equal(ui.messages.length, 2)
  ui.change("target", "route")
  ui.change("channel", "Microphone")
  ui.change("mix", "Live")
  ui.change("op", "set")
  assert.equal(ui.messages.at(-1).payload.percent, 100)
  ui.change("percent", 42)
  assert.deepEqual(ui.messages.at(-1), {
    event: "setSettings",
    context: "inspector",
    action: "app.hypewave.mixer.level",
    payload: { target: "route", channel: "Microphone", mix: "Live", op: "set", percent: 42 },
  })
  ui.change("percent", 250)
  ui.receive({ type: "offline" })
  assert.equal(ui.messages.at(-1).payload.percent, 42)
  assert.match(ui.status.textContent, /Local agent control/)
  assert.equal(ui.field("channel").value, "Microphone")
})

test("inspector distinguishes keys, dials, pads and destructive disconnects", async () => {
  const dial = await inspector("level", {}, "Encoder")
  assert.equal(dial.field("step").value, 2)
  assert.equal(dial.field("op"), undefined)
  const pad = await inspector("pad")
  pad.receive({ type: "list", pads: ["Music & applause"] })
  assert.equal(pad.field("name").options.at(-1).text, "Music & applause")
  const route = await inspector("route")
  route.receive({ type: "list", channels: ["Music"], mixes: ["Live"] })
  assert.match(route.status.textContent, /clears its level/)
  const effect = await inspector("effect")
  effect.change("effect", "high_pass")
  assert.equal(effect.messages.at(-1).payload.effect, "high_pass")
})
