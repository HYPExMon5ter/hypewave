<script lang="ts">
  import { onMount, untrack } from "svelte"
  import { RefreshCw, Trash2, Check, Plus, X, Search, ChevronRight } from "@lucide/svelte"
  import { studio as s } from "./studio.svelte"
  import {
    colors,
    icons,
    neutral,
    level,
    pluginName,
    saveSelectedEffect,
    type Kind,
    type Device,
  } from "./model"
  import Dialog from "./Dialog.svelte"
  import Fader from "./Fader.svelte"

  let {
    index,
    output,
    fx,
    device,
    close,
  }: { index: number; output: boolean; fx: boolean; device?: Device; close: () => void } = $props()
  let p = $derived(s.profile)
  let c = $derived(p.channels[index])
  function signalLabel(slot: number) {
    const previous =
      c.inserts?.slice(0, slot).filter((f) => !f.bypass && !f.reason && f.path).length ?? 0
    if (s.editing) return "Updating…"
    const state = s.status?.pluginActivity?.[index]?.[previous]
    if (!state) return ""
    return {
      waiting: "Waiting for signal",
      changed: "Audio changed",
      unchanged: "Audio unchanged",
      bypassed: "Dry fallback",
    }[state]
  }
  let item = $derived(output ? p.mixes[index] : c)
  let Icon = $derived(icons[item.kind])
  let tab = $state(untrack(() => (fx ? "Audio effects" : output ? "Outputs" : "Sources")))
  let ask = $state(false)
  let query = $state("")
  let rename = $state(untrack(() => item.name))
  let peak = $derived(output ? s.status?.peaks.mixes[index] : s.status?.peaks.channels[index])
  let owners = $derived(
    new Map((output ? p.mixes : p.channels).flatMap((b, i) => b.devices.map((d) => [d.id, i] as const)))
  )
  let groups = $derived(
    output
      ? [{ label: "Audio devices", items: s.inventory.outputs }]
      : [
          { label: "Inputs", items: s.inventory.inputs },
          { label: "Apps", items: s.inventory.apps },
          { label: "Built in", items: s.sources.slice(-2) },
        ]
  )
  function toggle(d: Device) {
    const found = item.devices.findIndex((a) => a.id === d.id)
    const devices = found !== -1 ? item.devices.filter((a) => a.id !== d.id) : [...item.devices, d]
    if (output) {
      void s.changeOutputs(p.listen, p.monitor, { mix: index, devices })
      return
    }
    if (found !== -1 || !owners.has(d.id)) void s.changeSources(index, devices)
  }
  async function chooseEffect(select: HTMLSelectElement) {
    if (!(await s.changeEffects(index, select.value || null, c.inserts))) {
      select.value = c.plugin ?? ""
    }
  }
  async function enableEffect(slot: number, box: HTMLInputElement) {
    const inserts = c.inserts!.map((fx, i) => (i === slot ? { ...fx, bypass: !box.checked } : fx))
    if (!(await s.changeEffects(index, c.plugin, inserts))) box.checked = !c.inserts![slot].bypass
  }
  function done() {
    if (s.resizing) return
    item.name = rename.trim() || item.name
    close()
  }
  function remove() {
    if (s.locked) return
    if (output) {
      p.mixes.splice(index, 1)
      p.channels.forEach((ch) => ch.sends.splice(index, 1))
      if (p.listen === index) {
        p.listen = 0
        p.monitor = null
      } else if (p.listen > index) p.listen--
      void s.connect()
    } else {
      void s.removeChannel(index, close)
      return
    }
    close()
  }
  onMount(() => {
    if (device && !owners.has(device.id)) query = device.name
    if (fx) void s.listPlugins()
  })
</script>

<Dialog title={output ? "Mix settings" : "Channel settings"} close={done} wide>
  <div class="editor">
    <div class="identity">
      <div class="big-tile" style:background={colors[item.kind]}><Icon size={42} /></div>
      <input class="text" aria-label="Name" maxlength="40" bind:value={rename} placeholder={item.name} />
      <Fader name={item.name + " master"} level={item.level} {peak} change={(v) => (item.level = v)} />
      <div class="chooser">
        {#each Object.entries(icons) as [key, Choice]}
          <button
            class="btn-icon"
            title={key}
            aria-label={"Icon " + key}
            class:selected={item.kind === key}
            onclick={() => (item.kind = key as Kind)}
            ><Choice size={17} color={colors[key as Kind]} /></button
          >
        {/each}
      </div>
      <div class="spacer"></div>
      {#if ask}
        <div class="actions">
          <button class="secondary" disabled={s.locked} onclick={() => (ask = false)}>Cancel</button
          ><button class="danger" disabled={s.locked} onclick={remove}>Remove</button>
        </div>
      {:else}
        <button
          class="danger"
          disabled={s.locked || (output ? p.mixes : p.channels).length === 1}
          onclick={() => (ask = true)}><Trash2 size={14} />Remove {output ? "mix" : "channel"}</button
        >
      {/if}
    </div>
    <div class="editor-right">
      <div class="tabs">
        {#each output ? ["Outputs", "Channels"] : ["Sources", "Audio effects", "Mixes"] as t}
          <button
            class:current={tab === t}
            onclick={() => {
              tab = t
              if (t === "Audio effects") void s.listPlugins()
            }}>{t}</button
          >
        {/each}
      </div>
      <div class="scroll">
        {#if !output && s.editing}<p class="hint" role="status">Updating channel…</p>{/if}
        {#if tab === "Sources" || tab === "Outputs"}
          {#if !output && c.sends.every((send) => !send)}
            <p class="hint">
              Choose a source, then select <b>Mixes</b> to send it to your headphones or stream.
            </p>
          {/if}
          {#if output}
            {#if s.outputError}<p class="warning" role="alert">{s.outputError}</p>{/if}
            {#if s.switching}<p class="hint" role="status">Switching outputs…</p>{/if}
            {#if p.monitor && p.listen !== index}
              <button class="row" disabled={s.locked} onclick={() => s.changeOutputs(index, p.monitor)}>
                <span class="ell">Listen on {p.monitor.name}</span><small>Switch monitor</small>
              </button>
            {/if}
          {/if}
          <div class="actions">
            <label class="find"
              ><Search size={15} /><input
                type="search"
                aria-label="Search"
                placeholder={output ? "Search outputs" : "Search devices and apps"}
                bind:value={query}
              /></label
            >
            <button
              class="btn-icon tool"
              aria-label="Refresh list"
              title="Refresh list"
              disabled={s.scanning}
              onclick={() => s.refresh()}><RefreshCw size={16} /></button
            >
          </div>
          {#if output && p.listen === index && p.monitor}
            <div class="row"><span class="ell">{p.monitor.name}</span><small>Monitor</small></div>
          {/if}
          {#each item.devices as d, i}
            {#if s.missing(d, output)}
              {@const replacement = output ? undefined : s.replacement(d)}
              <div class="row">
                <span class="ell warning">{d.name} · Unavailable</span>
                {#if replacement}
                  <button
                    class="secondary"
                    disabled={s.locked}
                    onclick={() => {
                      if (s.replacement(d)?.id === replacement.id)
                        void s.changeSources(
                          index,
                          item.devices.map((device, j) => (i === j ? replacement : device))
                        )
                    }}>Reconnect {replacement.name}</button
                  >
                {/if}
                <button
                  class="btn-icon"
                  aria-label={"Remove unavailable " + d.name}
                  title="Remove unavailable device"
                  disabled={s.locked}
                  onclick={() => toggle(d)}><X size={16} /></button
                >
              </div>
            {/if}
          {/each}
          {#if !output}
            {#if c.linked?.length}
              <details>
                <summary
                  >{c.linked.length} saved app assignments · {p.auto.enabled
                    ? "Watching"
                    : "Auto-detect off"}</summary
                >
                {#each c.linked as name, i}
                  <button
                    class="row"
                    disabled={s.locked}
                    title="Remove saved assignment"
                    onclick={() => c.linked?.splice(i, 1)}>{name}<X size={14} /></button
                  >
                {/each}
              </details>
            {/if}
            {#each s.detected[index] ?? [] as d}
              <div class="row enabled">
                <span class="ell">{d.name}</span><small>Auto-detected</small>
              </div>
            {/each}
          {/if}
          {#each groups as group}
            <h3>{group.label}</h3>
            {#each group.items.filter((a) => a.name.toLowerCase().includes(query.toLowerCase())) as d}
              {@const owner = owners.get(d.id)}
              {@const here = owner === index}
              {@const elsewhere = owner !== undefined && !here}
              {@const monitor = output && p.monitor?.id === d.id}
              <button
                class="row"
                title={d.name}
                class:chosen={here}
                aria-pressed={here}
                disabled={s.locked || elsewhere || monitor}
                onclick={() => toggle(d)}
              >
                <span class="ell">{d.name}</span>
                {#if elsewhere}<small class="ell">{(output ? p.mixes : p.channels)[owner!].name}</small>
                {:else if monitor}<small>Monitor</small>
                {:else if here}<Check size={16} />
                {:else}{#if d.default}<small>Default</small>{/if}<Plus size={15} />{/if}
              </button>
            {:else}
              <p class="hint">
                {group.label === "Apps" ? "Play audio in an app and refresh the list." : "No matches"}
              </p>
            {/each}
          {/each}
          {#if !output}<p class="hint">
              App capture keeps the original playback. Avoid sending it back to the same speakers. The
              test tone plays continuously while mixing.
            </p>
          {:else}<p class="hint">
              Use a virtual output to send this mix to a call or recording app. Avoid routing a cable
              back into itself.
            </p>{/if}
          {#each s.inventory.warnings as message}<p class="warning">{message}</p>{/each}
        {:else if tab === "Audio effects"}
          {#if s.status?.pluginFaults[index]}
            <div class="row">
              <span class="warning">{s.status.pluginFaults[index]}</span>
              <button
                class="secondary"
                disabled={s.locked}
                onclick={() => s.changeEffects(index, c.plugin, c.inserts)}>Retry effects</button
              >
            </div>
          {/if}
          <div class="section-title">
            <h3>Built-in effects</h3>
            <button class="quiet" onclick={() => (c.effects = neutral())}>Reset</button>
          </div>
          <label class="row"
            >High-pass filter <small>80 Hz</small><input
              type="checkbox"
              bind:checked={c.effects.highPass}
            /></label
          >
          <label class="row"
            >Compressor <input type="checkbox" bind:checked={c.effects.compressor} /></label
          >
          <label class="row"
            >Noise gate <input
              type="checkbox"
              checked={c.effects.gate !== null}
              onchange={(e) => (c.effects.gate = e.currentTarget.checked ? -48 : null)}
            /></label
          >
          {#if c.effects.gate !== null}
            <label class="row"
              >Threshold <input type="range" min="-75" max="-12" bind:value={c.effects.gate} /><small
                >{c.effects.gate} dB</small
              ></label
            >
          {/if}
          <label class="row"
            >Bass <input type="range" min="-12" max="12" bind:value={c.effects.bass} /><small
              >{c.effects.bass} dB</small
            ></label
          >
          <label class="row"
            >Treble <input type="range" min="-12" max="12" bind:value={c.effects.treble} /><small
              >{c.effects.treble} dB</small
            ></label
          >
          {#if c.inserts?.length}
            <h3>Saved effects</h3>
            <p class="hint">
              Each label compares recent input and output. A gate or compressor may leave some sounds
              unchanged.
            </p>
            {#each c.inserts as fx, slot}
              {@const activity = !fx.bypass && !fx.reason && fx.path ? signalLabel(slot) : ""}
              <div class="row">
                <span class="ell" title={fx.name}
                  >{slot + 1}. {fx.name}<br /><small
                    >{fx.reason || (fx.state ? "Saved preset" : "Default preset")}{fx.parameters
                      ? " · " + Object.keys(fx.parameters).length + " overrides"
                      : ""}{activity ? " · " + activity : ""}</small
                  ></span
                >
                {#if fx.parameters && Object.keys(fx.parameters).length}
                  <button
                    class="quiet"
                    disabled={s.locked}
                    aria-label={"Clear overrides for " + fx.name}
                    title="Restore the saved preset or plugin defaults"
                    onclick={() =>
                      s.changeEffects(
                        index,
                        c.plugin,
                        c.inserts?.map((f, i) => (i === slot ? { ...f, parameters: undefined } : f))
                      )}>Reset</button
                  >
                {/if}
                <input
                  type="checkbox"
                  aria-label={"Enable " + fx.name}
                  checked={!fx.bypass && !fx.reason && !!fx.path}
                  disabled={s.locked || !!fx.reason || !fx.path}
                  onchange={(e) => enableEffect(slot, e.currentTarget)}
                />
                <button
                  class="btn-icon"
                  title="Remove saved effect"
                  aria-label={"Remove " + fx.name}
                  disabled={s.locked}
                  onclick={() =>
                    s.changeEffects(
                      index,
                      c.plugin,
                      c.inserts?.filter((_, i) => i !== slot)
                    )}><Trash2 size={15} /></button
                >
              </div>
            {/each}
          {/if}
          <div class="section-title">
            <h3>VST3 effect</h3>
            <button class="btn-icon" title="Scan installed VST3 effects" onclick={() => s.listPlugins()}
              ><RefreshCw size={14} /></button
            >
          </div>
          <select
            aria-label="VST3 effect"
            disabled={s.locked || (c.inserts?.length ?? 0) >= 32}
            value={c.plugin ?? ""}
            onchange={(e) => chooseEffect(e.currentTarget)}
          >
            <option value="">Choose an effect</option>
            {#each s.plugins as path}<option value={path} title={path}>{pluginName(path)}</option>{/each}
          </select>
          {#if c.plugin}
            <div class="actions">
              <small>{signalLabel(c.inserts?.length ?? 0)}</small>
              <button class="secondary" disabled={s.locked} onclick={() => saveSelectedEffect(c)}>
                <Plus size={14} />Save to channel
              </button>
            </div>
          {/if}
          <p class="hint">
            {s.plugins.length === 0 ? "No VST3 effects found. " : ""}Try a stereo effect for this session
            or save it for future starts. Only choose trusted plugins. They run with your permissions.
          </p>
        {:else}
          <p class="hint">Select the routes to keep in this {output ? "mix" : "channel"}.</p>
          {#each output ? p.channels : p.mixes as b, i}
            {@const ch = output ? p.channels[i] : c}
            {@const mix = output ? index : i}
            <button
              class="row"
              class:chosen={!!ch.sends[mix]}
              aria-pressed={!!ch.sends[mix]}
              onclick={() => (ch.sends[mix] = ch.sends[mix] ? null : level())}
            >
              <span class="ell">{b.name}</span>{#if ch.sends[mix]}<Check size={16} />{:else}<ChevronRight
                  size={16}
                />{/if}
            </button>
          {/each}
        {/if}
      </div>
    </div>
  </div>
  <div class="bottom"><button class="primary" disabled={s.resizing} onclick={done}>Done</button></div>
</Dialog>
