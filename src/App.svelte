<script lang="ts">
  import { onMount } from "svelte"
  import { isTauri, invoke } from "@tauri-apps/api/core"
  import { getCurrentWindow } from "@tauri-apps/api/window"
  import { Minus, BookOpen, ArrowRightLeft } from "@lucide/svelte"
  import Setup from "./Setup.svelte"
  import Guides from "./Guides.svelte"
  import Files from "./Files.svelte"
  import { answered, firstLaunch, markSeen, streamCheck, type BroadcastApp, type Mode } from "./setup"
  import type { Profile, Clip } from "./model"
  import Dialog from "./Dialog.svelte"
  import {
    Menu,
    SlidersHorizontal,
    Workflow,
    AudioLines,
    Mic,
    Cable,
    Settings,
    Square,
    ChevronDown,
    Plus,
    RefreshCw,
    X,
    ListCollapse,
    AudioWaveform,
    Headphones,
    CircleAlert,
    ScanSearch,
  } from "@lucide/svelte"
  import logo from "../assets/hypewave.svg"
  import { studio as s } from "./studio.svelte"
  import { usage } from "./usage.svelte"
  import { agent } from "./control.svelte"
  import { bus, channel, colors, icons, level, meter, outputs, type Device, type Peak } from "./model"
  import Fader from "./Fader.svelte"
  import Editor from "./Editor.svelte"
  import Flow from "./Flow.svelte"
  import Board from "./Board.svelte"
  import Preferences from "./Preferences.svelte"

  const nav = {
    Mixer: SlidersHorizontal,
    "Audio Flow": Workflow,
    Soundboard: AudioLines,
    Guides: BookOpen,
  }
  const options = { "Auto-detect": ScanSearch, "Virtual devices": Cable, Settings }
  let page = $state<keyof typeof nav>("Mixer")
  let modal = $state<keyof typeof options | null>(null)
  let edit = $state<{ output: boolean; index: number; fx: boolean; device?: Device } | null>(null)
  let p = $derived(s.profile)
  let first = $state(firstLaunch())
  let countUsage = $state(true)
  let wizard = $state(false)
  let files = $state<"offer" | "files" | null>(null)
  let last = $state<Profile | null>(null)
  let tutorial = $state("Everyday")
  let tool = $state<BroadcastApp>("OBS Studio")
  let recap = $derived(streamCheck(p))
  function leaveSetup() {
    markSeen()
    first = false
    wizard = false
  }
  function useLayout(next: Profile, mode: Mode, app: BroadcastApp) {
    last = JSON.parse(JSON.stringify(p))
    s.replaceProfile(next)
    tool = app
    tutorial = mode === "stream" ? "Twitch & VOD" : mode === "pads" ? "Soundboard" : "Everyday"
    page = mode === "stream" ? "Guides" : mode === "pads" ? "Soundboard" : "Mixer"
    leaveSetup()
  }
  function imported(next: Profile | null) {
    if (next) {
      last = JSON.parse(JSON.stringify(p))
      s.replaceProfile(next)
      page = "Mixer"
    } else page = "Soundboard"
    files = null
    leaveSetup()
  }
  function undo() {
    if (last && !s.locked) {
      s.replaceProfile(last)
      last = null
      page = "Mixer"
    }
  }
  let sources = $derived(
    p.channels.reduce((n, c) => n + s.devices(c).filter((d) => !s.missing(d)).length, 0)
  )
  let outputCount = $derived(
    p.mixes.reduce((n, _, i) => n + outputs(p, i).filter((d) => !s.missing(d, true)).length, 0)
  )
  let problems = $derived(
    s.status?.pluginFaults.flatMap((error, i) =>
      error && p.channels[i] ? [p.channels[i].name + " · " + error] : []
    ) ?? []
  )
  let activeInputs = $derived.by(() => {
    const relevant = s.inventory.inputs.filter(
      (d) =>
        /\b(mic|microphone|headset)\b/i.test(d.name) ||
        p.channels.some((c) => c.devices.some((i) => i.id === d.id))
    )
    return relevant.length ? relevant : s.inventory.inputs.filter((d) => d.default)
  })
  let customBar = $state(false)
  let picking = $state(false)
  function windowAction(action: "minimize" | "toggleMaximize" | "close") {
    getCurrentWindow()
      [action]()
      .catch((e) => (s.error = String(e)))
  }
  function open(index: number, output = false, fx = false) {
    edit = { index, output, fx }
  }
  function openInput(device?: Device) {
    const assigned = p.channels.findIndex((c) => c.devices.some((d) => d.id === device?.id))
    let index =
      assigned >= 0 ? assigned : p.channels.findIndex((c) => c.kind === "mic" && !c.devices.length)
    if (index < 0) index = p.channels.findIndex((c) => c.kind === "mic")
    edit = { output: false, index: Math.max(index, 0), fx: false, device }
  }
  async function add(output = false) {
    if (s.locked) return
    if (output) {
      p.mixes.push(bus("New Mix", "personal"))
      for (const c of p.channels) c.sends.push(null)
      void s.connect()
      open(p.mixes.length - 1, true)
    } else {
      const next = channel(
        "New channel",
        "other",
        p.mixes.map(() => 0)
      )
      if (await s.addChannel(next)) open(p.channels.length - 1)
    }
  }
  async function chooseMonitor(select: HTMLSelectElement, device: boolean) {
    const mix = device ? p.listen : Number(select.value)
    const next = device ? (s.inventory.outputs.find((d) => d.id === select.value) ?? null) : p.monitor
    if (!(await s.changeOutputs(mix, next))) {
      select.value = device ? (p.monitor?.id ?? "") : String(p.listen)
    }
  }
  function scaled(peak: Peak | undefined, gain: number): Peak | undefined {
    return peak ? [peak[0] * gain, peak[1] * gain] : undefined
  }
  s.watch()
  async function initialize() {
    if (!isTauri()) {
      await s.refresh()
      return
    }
    s.busy = "Opening…"
    try {
      void getCurrentWindow()
        .isDecorated()
        .then((v) => (customBar = !v))
        .catch((e) => (s.error = String(e)))
      const [found] = await Promise.all([
        answered() ? false : invoke<boolean>("wave_available").catch(() => false),
        s.refresh(),
        invoke<Clip[]>("load_board")
          .then((list) => (s.clips = list))
          .catch((e) => (s.error = String(e))),
      ])
      if (found) files = "offer"
      else wizard = first
    } finally {
      s.busy = ""
    }
  }
  onMount(() => {
    void initialize().then(() => {
      if (isTauri()) {
        void s.connect().then(() => agent.restore())
        void s.checkCables(null, true)
      }
    })
    return usage.mount()
  })
</script>

<div class="frame" class:customBar>
  <div class="titlebar" data-tauri-drag-region>
    <button
      class="btn-icon"
      title="Toggle sidebar"
      aria-label="Toggle sidebar"
      onclick={() => (p.collapsed = !p.collapsed)}><Menu size={18} /></button
    >
    <img src={logo} alt="" width="20" height="20" /><strong>HYPE<span>Wave</span></strong>
    <div class="spacer" data-tauri-drag-region></div>
    {#if customBar}
      <button aria-label="Minimize window" onclick={() => windowAction("minimize")}
        ><Minus size={15} /></button
      >
      <button aria-label="Maximize or restore" onclick={() => windowAction("toggleMaximize")}
        ><Square size={12} /></button
      >
      <button class="close-window" aria-label="Close window" onclick={() => windowAction("close")}
        ><X size={16} /></button
      >
    {/if}
  </div>
  <div class="shell" class:collapsed={p.collapsed} class:compact={p.compact}>
    <aside>
      <div class="sidebar-group">
        <p class="label">Audio devices</p>
        {#each activeInputs.slice(0, 4) as d}
          <button class="side" title={d.name} aria-label={d.name} onclick={() => openInput(d)}>
            <Mic size={16} /><span class="ell">{d.name.replace(/^Mic In \((.+)\)$/i, "$1")}</span>
          </button>
        {:else}
          <button class="side" title="Choose input" onclick={() => openInput()}
            ><Mic size={18} /><span>Choose input</span></button
          >
        {/each}
      </div>
      <div class="sidebar-group tools">
        <p class="label">Tools</p>
        {#each Object.entries(nav) as [name, Icon]}
          <button
            class="side"
            title={name}
            aria-label={name}
            class:active={page === name}
            onclick={() => (page = name as keyof typeof nav)}
          >
            <Icon size={17} /><span>{name}</span>
          </button>
        {/each}
      </div>
      <div class="spacer"></div>
      <div class="sidebar-group lower">
        {#each Object.entries(options) as [name, Icon]}
          <button
            class="side"
            title={name}
            aria-label={name}
            onclick={() => (modal = name as keyof typeof options)}
          >
            <Icon size={17} /><span>{name}</span>
            {#if name === "Auto-detect" && p.auto.enabled}<i class="dot live"></i>{/if}
          </button>
        {/each}
      </div>
    </aside>
    <main>
      <header>
        <h1>{page}</h1>
        <div class="spacer"></div>
        {#if page === "Mixer"}
          <div class="monitor">
            <label class="drop">
              <span class="label">{s.switching ? "Switching…" : "Listening to"}</span>
              <select
                aria-label="Monitor mix"
                value={p.listen}
                onchange={(e) => chooseMonitor(e.currentTarget, false)}
                disabled={s.locked}
                title="Choose which mix to hear on your monitor"
              >
                {#each p.mixes as m, i}<option value={i}>{m.name}</option>{/each}
              </select><ChevronDown size={14} />
            </label>
            <label class="drop output">
              <span class="label">on</span>
              <select
                aria-label="Monitor device"
                disabled={s.locked}
                value={p.monitor?.id ?? ""}
                title={p.monitor?.name ?? "Choose headphones or speakers"}
                onchange={(e) => chooseMonitor(e.currentTarget, true)}
              >
                <option value="">No monitor</option>
                {#if p.monitor && s.missing(p.monitor, true)}<option value={p.monitor.id}
                    >{p.monitor.name} (offline)</option
                  >{/if}
                {#each s.inventory.outputs as d}
                  {@const owner = p.mixes.find((m) => m.devices.some((o) => o.id === d.id))}
                  <option value={d.id} disabled={!!owner}
                    >{d.name}{owner ? " · Assigned to " + owner.name : ""}</option
                  >
                {/each}
              </select><ChevronDown size={14} />
            </label>
          </div>
          <button
            class="btn-icon tool"
            class:selected={p.compact}
            title="Compact view"
            aria-label="Compact view"
            aria-pressed={p.compact}
            onclick={() => (p.compact = !p.compact)}><ListCollapse size={18} /></button
          >
        {:else if page === "Soundboard"}
          <button class="secondary" onclick={() => s.importClip()}><Plus size={16} />Add sounds</button>
        {/if}
        <button
          class="btn-icon tool"
          disabled={s.scanning}
          title="Refresh devices and apps"
          aria-label="Refresh devices and apps"
          onclick={() => s.refresh()}><RefreshCw size={16} class={s.scanning ? "spin" : ""} /></button
        >
        <button
          class="btn-icon tool"
          title="Import or export"
          aria-label="Import or export"
          onclick={() => (files = "files")}><ArrowRightLeft size={16} /></button
        >
        {#if !s.running && !s.busy}
          <button class="secondary" onclick={() => s.refresh()}>Retry audio</button>
        {/if}
      </header>
      {#if s.cableOffer !== "dismissed" && (s.cables?.installer || s.cableMessage || s.finishCableSetup) && !wizard && !files && !first && !modal && !edit && !picking}
        <div class="usage-choice">
          <Cable size={18} />
          <span role="status"
            >{s.cableMessage ||
              (s.finishCableSetup
                ? "USBip detected. After restarting Windows, choose how many virtual cables to create."
                : "Send mixes to OBS or Discord with virtual cables. You can set this up later in Virtual devices.")}</span
          >
          <button class="secondary" onclick={() => (modal = "Virtual devices")}>
            {s.cableMessage ? "View setup" : s.finishCableSetup ? "Choose cables" : "Set up cables"}
          </button>
          {#if s.cableSetup !== "working"}
            <button class="secondary" onclick={() => s.saveCableOffer("dismissed")}
              >{s.cableMessage ? "Dismiss setup" : "Not now"}</button
            >
          {/if}
        </div>
      {/if}
      {#if usage.origin && usage.choice === null && !wizard && !files && !first}
        <div class="usage-choice">
          <label><input type="checkbox" bind:checked={countUsage} /> Share basic usage counts</label>
          <span
            >Every 15 minutes, share a random install ID, OS family and app version with {usage.origin}.
            No audio or settings. Change this in Settings.</span
          >
          <button class="secondary" onclick={() => usage.select(countUsage)}>Save choice</button>
        </div>
      {/if}

      {#if s.error && !edit && !modal && !wizard && !files && !picking}
        <div class="notice" role="alert">
          <CircleAlert size={17} /><span>{s.error}</span><button
            class="btn-icon"
            aria-label="Dismiss"
            onclick={() => (s.error = "")}><X size={16} /></button
          >
        </div>
      {/if}
      {#if s.unavailable.length && !edit && !modal}
        <div class="notice">
          <CircleAlert size={17} />
          <span
            >Offline · {s.unavailable.map((d) => d.name).join(", ")}. Refresh devices or choose a
            replacement.</span
          >
        </div>
      {/if}
      {#if s.outputError && !edit && !modal}
        <div class="notice" role="alert">
          <CircleAlert size={17} /><span>{s.outputError}</span><button
            class="btn-icon"
            aria-label="Dismiss output error"
            onclick={() => (s.outputError = "")}><X size={16} /></button
          >
        </div>
      {/if}
      {#each [...problems, ...s.automationErrors, ...(s.status?.deviceFaults ?? [])] as message}<div
          class="notice"
        >
          {message}
        </div>{/each}
      {#if recap.included.length && page === "Mixer"}
        <div class="notice">
          Music is routed to VOD. <button
            class="secondary"
            onclick={() => recap.included.forEach((c) => (c.sends[recap.vod] = null))}
            >Disconnect music</button
          >
        </div>
      {/if}

      {#if page === "Mixer"}
        <section class="workspace" aria-label="Routing matrix">
          <div class="matrix" style:--mixes={p.mixes.length}>
            <div class="corner">
              <button class="quiet" onclick={() => (picking = true)}><Plus size={15} />Add source</button
              >
            </div>
            {#each p.mixes as m, j}
              {@const Icon = icons[m.kind]}
              {@const n = outputs(p, j).length}
              {@const volume = Math.max(...(s.status?.peaks.mixes[j] ?? [0]))}
              <button
                class="mix card"
                class:listen={j === p.listen}
                class:cut={m.level.mute}
                onclick={() => open(j, true)}
                aria-label={"Edit " + m.name}
              >
                <span class="tile"><Icon size={20} /></span>
                <span class="ell"
                  ><b class="ell">{m.name}</b><small
                    >{m.level.mute
                      ? "Muted"
                      : n === 0
                        ? "Add output"
                        : n + " output" + (n !== 1 ? "s" : "")}</small
                  ></span
                >
                <span class="meter"><i style:width={meter(volume) + "%"}></i></span>
              </button>
            {/each}
            <button
              class="btn-icon tool addmix"
              aria-label="Create mix"
              title={p.mixes.length === 5 ? "Up to five mixes" : "Create mix"}
              disabled={s.locked || p.mixes.length === 5}
              onclick={() => add(true)}><Plus size={20} /></button
            >
            {#each p.channels as c, i}
              {@const Icon = icons[c.kind]}
              {@const peak = s.status?.peaks.channels[i]}
              {@const devices = s.devices(c)}
              <div class="strip card" class:cut={c.level.mute}>
                <button
                  class="channel"
                  aria-label={"Edit " + c.name}
                  title={devices.map((d) => d.name).join(", ") || "Choose a device or app"}
                  onclick={() => open(i)}
                >
                  <span class="tile" style:background={colors[c.kind]}
                    ><Icon size={21} strokeWidth={2.2} /></span
                  >
                  <span class="ell"
                    ><b class="ell">{c.name}</b>
                    {#if devices.length}
                      <small class="ell" class:missing={c.devices.some((d) => s.missing(d))}>
                        {devices.length > 1 ? devices.length + " sources" : devices[0].name}
                      </small>
                    {/if}
                  </span>
                </button>
                <Fader level={c.level} name={c.name} {peak} change={(v) => (c.level = v)} />
                <button
                  class="btn-icon fx"
                  class:enabled={!!c.plugin ||
                    c.inserts?.some((f) => !f.bypass && !f.reason) ||
                    Object.values(c.effects).some(Boolean)}
                  title="Audio effects"
                  aria-label={c.name + " effects"}
                  onclick={() => open(i, false, true)}><AudioWaveform size={18} /></button
                >
              </div>
              {#each p.mixes as m, j}
                {@const send = c.sends[j]}
                {@const route = c.name + " to " + m.name}
                {#if send}
                  <div class="route card" class:cut={send.mute}>
                    <Fader
                      level={send}
                      name={route}
                      peak={scaled(peak, send.mute ? 0 : send.gain)}
                      change={(v) => (c.sends[j] = v)}
                    />
                    <button
                      class="disconnect"
                      title="Disconnect"
                      aria-label={"Disconnect " + route}
                      onclick={() => (c.sends[j] = null)}><X size={12} /></button
                    >
                  </div>
                {:else}
                  <button
                    class="empty"
                    title={"Connect " + route}
                    aria-label={"Connect " + route}
                    onclick={() => (c.sends[j] = level())}><Plus size={18} /></button
                  >
                {/if}
              {/each}
              <div></div>
            {/each}
            <button
              class="create card"
              disabled={s.locked || p.channels.length >= 32}
              title={p.channels.length >= 32 ? "Up to 32 channels" : "Create channel"}
              onclick={() => add()}><Plus size={17} />Create channel</button
            >
          </div>
        </section>
      {:else if page === "Audio Flow"}
        <Flow {open} />
      {:else if page === "Guides"}
        <Guides
          setup={() => (wizard = true)}
          {undo}
          available={!!last}
          go={(v) => (page = v)}
          cables={() => (modal = "Virtual devices")}
          listen={(fx) => open(0, false, fx)}
          bind:tutorial
          bind:tool
        />
      {:else}
        <Board />
      {/if}
      <footer>
        <i class="dot" class:live={s.running}></i>{s.busy ||
          (s.running ? "Mixing" : "Audio unavailable")}
        <span class="separator"></span>48 kHz<span class="separator"></span>Stereo
        {#if agent.enabled}<button class="quiet" onclick={() => (modal = "Settings")}
            >Local control on</button
          >{/if}
        {#if s.status?.dropped}<span
            class="warning"
            title="Audio skipped when a queue filled or fell too far behind"
            >{s.status.dropped} dropped frames</span
          >{/if}
        {#if s.status?.underruns}<span
            class="warning"
            title="A buffer ran out of audio and had to refill. Paused apps may also cause this."
            >{s.status.underruns} {s.status.underruns === 1 ? "underrun" : "underruns"}</span
          >{/if}
        {#if s.status?.glitches}<span
            class="warning"
            title="The audio device reported a brief interruption. Mixing can continue."
            >{s.status.glitches} {s.status.glitches === 1 ? "device glitch" : "device glitches"}</span
          >{/if}
        <div class="spacer"></div>
        <Headphones size={14} />{outputCount
          ? outputCount + " output" + (outputCount === 1 ? "" : "s")
          : "Meters only · No outputs"}
        <span class="separator"></span>{sources} source{sources === 1 ? "" : "s"}
      </footer>
    </main>
  </div>
</div>
{#if picking}
  <Dialog title="Choose a channel" close={() => (picking = false)}>
    <div class="pref scroll pick-channel">
      <button
        class="row"
        disabled={s.locked || p.channels.length >= 32}
        onclick={() => {
          picking = false
          void add()
        }}
      >
        <Plus size={16} />Create channel
      </button>
      {#each p.channels as c, i}
        {@const Icon = icons[c.kind]}
        <button
          class="row"
          onclick={() => {
            picking = false
            open(i)
          }}
        >
          <Icon size={18} color={colors[c.kind]} /><span class="ell">{c.name}</span>
          <small>{s.devices(c).length || "Add source"}</small><Plus size={16} />
        </button>
      {/each}
    </div>
  </Dialog>
{/if}
{#if edit}<Editor {...edit} close={() => (edit = null)} />{/if}
{#if modal}<Preferences
    section={modal}
    close={() => (modal = null)}
    files={() => {
      modal = null
      files = "files"
    }}
    setup={() => {
      modal = null
      wizard = true
    }}
  />{/if}
{#if files}<Files
    offer={files === "offer"}
    close={(declined) => {
      files = null
      wizard = !!declined && first
    }}
    apply={imported}
  />{/if}
{#if wizard}<Setup initial={first} close={leaveSetup} apply={useLayout} />{/if}
