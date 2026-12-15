// The inspector is bundled with the plugin. Names supplied by the mixer are text only.
window.connectElgatoStreamDeckSocket = (port, context, registerEvent, _info, actionInfo) => {
  const { action, payload } = JSON.parse(actionInfo)
  const kind = action.split(".").at(-1)
  const dial = payload.controller === "Encoder"
  const settings = payload.settings ?? {}
  const controls = document.querySelector("#controls")
  const status = document.querySelector("#status")
  const refresh = document.querySelector("#refresh")
  const socket = new WebSocket("ws://127.0.0.1:" + port)
  let list = {}
  const send = (event, payload) => socket.send(JSON.stringify({ event, action, context, payload }))
  function field(name, label, input, fallback) {
    input.name = name
    input.value = settings[name] ?? fallback
    input.onchange = () => {
      if (!input.reportValidity() || socket.readyState !== 1) return
      settings[name] = input.type === "number" ? input.valueAsNumber : input.value
      if (settings.op === "set") settings.percent ??= 100
      send("setSettings", settings)
      if (name === "target" || name === "op") render()
    }
    const wrap = document.createElement("label")
    wrap.append(label, input)
    controls.append(wrap)
  }
  function select(name, label, options) {
    const input = document.createElement("select")
    for (const [value, text] of options) input.add(new Option(text, value))
    if (settings[name] && !options.some(([value]) => value === settings[name])) {
      input.add(new Option("Unavailable · " + settings[name], settings[name]))
    }
    field(name, label, input, options[0][0])
  }
  function source(name, label, key) {
    const names = list[key] || []
    select(name, label, [["", "Choose…"], ...names.map((value) => [value, value])])
  }
  function number(name, label, min, max, fallback) {
    const input = document.createElement("input")
    Object.assign(input, { type: "number", required: true, min, max, step: 1 })
    field(name, label, input, fallback)
  }
  function render() {
    controls.replaceChildren()
    if (kind === "pad") {
      source("name", "Sound", "pads")
      return
    }
    if (kind === "level") {
      select("target", "Control", [
        ["channel", "Channel"],
        ["mix", "Mix output"],
        ["route", "Channel in mix"],
      ])
    }
    const target = kind === "route" ? "route" : (settings.target ?? "channel")
    if (target !== "mix") source("channel", "Channel", "channels")
    if (target !== "channel") source("mix", "Mix", "mixes")
    if (kind === "effect")
      select("effect", "Effect", [
        ["compressor", "Compressor"],
        ["high_pass", "High-pass filter"],
      ])
    if (kind === "level") {
      if (!dial) {
        select("op", "Press", [
          ["toggle", "Toggle mute"],
          ["mute", "Mute"],
          ["unmute", "Unmute"],
          ["up", "Volume up"],
          ["down", "Volume down"],
          ["set", "Set volume"],
        ])
      }
      if (dial || ["up", "down"].includes(settings.op)) number("step", "Step (%)", 1, 25, dial ? 2 : 5)
      if (!dial && settings.op === "set") {
        number("percent", "Volume (%)", 0, 150, 100)
      }
    }
  }
  controls.onsubmit = (event) => event.preventDefault()
  refresh.onclick = () => send("sendToPlugin", { type: "refresh" })
  socket.onopen = () => {
    socket.send(JSON.stringify({ event: registerEvent, uuid: context }))
    refresh.disabled = false
    refresh.click()
  }
  socket.onmessage = (event) => {
    const message = JSON.parse(event.data)
    if (message.event !== "sendToPropertyInspector") return
    list = message.payload
    status.textContent =
      list.type === "list"
        ? dial
          ? "Turn for volume. Press or tap to toggle mute."
          : kind === "route"
            ? "Disconnecting a send clears its level. Reconnecting creates a new send at 100%."
            : "Close any dialog in HYPEWave before pressing a key."
        : "Open HYPEWave, enable Local agent control in Settings, then refresh."
    render()
  }
  socket.onclose = () => {
    status.textContent = "Reconnect to Stream Deck."
    refresh.disabled = true
  }
  render()
}
