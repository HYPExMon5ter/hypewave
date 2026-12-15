<script lang="ts">
  import { onMount, untrack } from "svelte"
  import { invoke } from "@tauri-apps/api/core"
  import {
    FolderOpen,
    ArrowDownToLine,
    AudioLines,
    ChevronRight,
    Import,
    SlidersHorizontal,
    Package,
  } from "@lucide/svelte"
  import Dialog from "./Dialog.svelte"
  import { studio as s } from "./studio.svelte"
  import { type Profile, type Clip, key } from "./model"
  import type { FilePreview } from "./transfer"
  import { answeredNow } from "./setup"

  let {
    offer,
    close,
    apply,
  }: { offer: boolean; close: (declined?: boolean) => void; apply: (p: Profile | null) => void } =
    $props()
  let view = $state(untrack(() => (offer ? "offer" : "files")))
  let busy = $state(false)
  let message = $state("")
  let errors = $state<string[]>([])
  let preview = $state<FilePreview | null>(null)
  let next = $state<Profile | null>(null)
  let trust = $state(false)
  let connect = $state(false)
  let action = $state("replace")
  let fx = $derived(
    next?.channels.flatMap((c) => c.inserts ?? []).filter((f) => f.path && !f.reason && !f.bypass) ?? []
  )
  let names = $derived(next?.channels.flatMap((c) => c.linked ?? []).length ?? 0)
  let local = $state(false)

  onMount(async () => {
    local = offer || (await invoke<boolean>("wave_available").catch(() => false))
  })
  function dismiss() {
    if (busy) return
    if (offer) answeredNow()
    if (preview) void invoke("finish_file", { action: "cancel" }).catch(() => {})
    close(offer)
  }
  async function read(kind: string) {
    if (busy || s.locked) return
    busy = true
    s.error = ""
    message = ""
    try {
      const data = await invoke<FilePreview | null>("preview_file", { kind })
      if (!data) return
      const { prepare } = await import("./transfer")
      if (data.profile || data.wave) await s.listPlugins()
      const prepared = prepare(data, s.inventory, s.plugins)
      preview = data
      next = prepared.next
      errors = prepared.warnings
      connect = !!next?.auto.enabled
      trust = false
      action = data.pads ? (data.profile ? "replace" : s.clips.length ? "append" : "replace") : "keep"
      view = "review"
    } catch (e) {
      s.error = String(e)
      void invoke("finish_file", { action: "cancel" }).catch(() => {})
    } finally {
      busy = false
    }
  }
  async function save(mode: string) {
    if (busy) return
    busy = true
    s.error = ""
    message = ""
    try {
      const mixer = mode === "board" ? null : (await import("./transfer")).portable(s.profile)
      const saved = await invoke<boolean>("export_file", {
        mixer,
        board: mode !== "mixer",
        overlap: s.profile.overlap,
      })
      if (saved) message = "Export saved to your computer."
    } catch (e) {
      s.error = String(e)
    } finally {
      busy = false
    }
  }
  async function confirm() {
    if (!preview || busy || s.locked) return
    busy = true
    let previous: string | null = null
    let staged = false
    try {
      const proposal: Profile | null = next ? JSON.parse(JSON.stringify(next)) : null
      if (proposal) {
        if (!trust) for (const c of proposal.channels) for (const fx of c.inserts ?? []) fx.bypass = true
        proposal.auto.enabled = connect
        proposal.overlap = preview.pads && action === "replace" ? preview.overlap : s.profile.overlap
        previous = localStorage.getItem(key)
        localStorage.setItem(key, JSON.stringify(proposal))
        staged = true
      }
      const clips = await invoke<Clip[]>("finish_file", { action })
      if (action !== "keep") {
        s.clips = clips
        if (!proposal && action === "replace") s.profile.overlap = preview.overlap
      }
      if (offer || preview.wave) answeredNow()
      apply(proposal)
    } catch (e) {
      if (staged) {
        if (previous === null) localStorage.removeItem(key)
        else localStorage.setItem(key, previous)
      }
      s.error = String(e)
    } finally {
      busy = false
    }
  }
</script>

<Dialog
  title={view === "offer"
    ? "Bring over your Wave Link setup?"
    : view === "review"
      ? "Review import"
      : "Import or export"}
  close={dismiss}
>
  <div class="scroll pref setup">
    {#if view === "offer"}
      <p>
        HYPEWave found Wave Link 3 on this computer. Review your channels, volumes, app assignments,
        effects and soundboard before importing.
      </p>
      <p class="hint">
        Your Wave Link settings stay untouched. Choose No thanks to dismiss this offer permanently. You
        can import later from Settings → Import or export.
      </p>
    {:else if view === "files"}
      <h3>Import</h3>
      {#if local}<button class="choice" disabled={busy || s.locked} onclick={() => read("wave")}
          ><Import size={20} /><span
            ><b>Import from Wave Link</b><small>Review the current setup on this computer.</small></span
          ><ChevronRight size={17} /></button
        >{/if}
      <div class="actions">
        <button class="secondary" disabled={busy || s.locked} onclick={() => read("backup")}
          ><FolderOpen size={15} />Open .hypewave</button
        >
        <button class="secondary" disabled={busy || s.locked} onclick={() => read("json")}
          >Wave Link 3 Settings.json</button
        >
      </div>
      {#if s.locked}<p class="hint">Wait for the current change to finish.</p>{/if}
      <h3>Export a local file</h3>
      {#each [{ id: "all", name: "Everything", description: "Mixer, app rules, plugin presets and sounds", Icon: Package }, { id: "mixer", name: "Mixer only", description: "Routing, levels, effects and app assignments", Icon: SlidersHorizontal }, { id: "board", name: "Soundboard only", description: "Pad names, audio and overlap preference", Icon: AudioLines }] as kind}
        {@const Icon = kind.Icon}
        <button class="choice" disabled={busy} onclick={() => save(kind.id)}
          ><Icon size={20} /><span><b>{kind.name}</b><small>{kind.description}</small></span
          ><ArrowDownToLine size={17} /></button
        >
      {/each}
      <p class="hint">
        Share the .hypewave file directly. Soundboard-only files contain no mixer settings or device
        names. Plugins must be installed separately.
      </p>
    {:else if preview}
      {#if next}
        <h2>
          {next.channels.length}
          {next.channels.length === 1 ? "channel" : "channels"} · {next.mixes.length}
          {next.mixes.length === 1 ? "mix" : "mixes"}
        </h2>
        <p>{next.mixes.map((m) => m.name).join(" · ")}</p>
        <p class="hint">{next.channels.map((c) => c.name).join(" · ")}</p>
        <p class="hint">
          This replaces your mixer and applies the routes immediately. Check volume and outputs first.
          Virtual inputs owned by another program need separate output cables.
        </p>
        {#if names || next.auto.enabled}
          <label class="row"
            >{names
              ? "Reconnect " + names + " saved app " + (names === 1 ? "assignment" : "assignments")
              : "Use saved auto-detection rules"}<input type="checkbox" bind:checked={connect} /></label
          >
          {#if names}
            <p class="hint">
              Matches by app name when audio starts. You can also turn this on later in Auto-detect.
            </p>
            <details>
              <summary>Review app assignments</summary>
              {#each next.channels.filter((c) => c.linked?.length) as c}
                <p class="hint"><b>{c.name}</b> · {c.linked?.join(", ")}</p>
              {/each}
            </details>
          {/if}
        {/if}
        {#if fx.length}
          <label class="row"
            >Enable {fx.length} matched VST3 {fx.length === 1 ? "effect" : "effects"} on import<input
              type="checkbox"
              bind:checked={trust}
            /></label
          >
          <p class="hint">
            {fx.map((f) => f.name).join(", ")}. Enable only for a trusted file and plugins. Saved presets
            may depend on the plugin version.
          </p>
        {/if}
      {:else}
        <h2>Soundboard only</h2>
        <p>Your mixer, devices and app rules stay unchanged.</p>
      {/if}
      {#if preview.pads}
        <p>
          {preview.pads.length}
          {preview.pads.length === 1 ? "pad" : "pads"}{preview.pads.length
            ? " · " + preview.pads.map((p) => p.name).join(", ")
            : ""}
        </p>
        <label class="setup-field"
          >Soundboard<select aria-label="Soundboard import mode" bind:value={action}>
            <option value="append">Add to my existing pads</option>
            <option value="replace">Replace all my pads</option>
            {#if next}<option value="keep">Keep my current pads</option>{/if}
          </select></label
        >
        {#if action === "replace" && s.clips.length}<p class="warning">
            This removes all {s.clips.length} of your current pads. Export a backup first if you want to keep
            them.
          </p>{/if}
      {:else}<p class="hint">Your current soundboard stays in place.</p>{/if}
      {#if errors.length}
        <h3>Needs attention</h3>
        {#each errors as warning}<p class="hint">• {warning}</p>{/each}
      {/if}
    {/if}
    {#if message}<p class="enabled" role="status">{message}</p>{/if}
  </div>
  <div class="bottom">
    {#if busy}<span class="hint">Working…</span>{/if}
    <div class="spacer"></div>
    <button class="secondary" disabled={busy} onclick={dismiss}
      >{view === "offer" ? "No thanks" : view === "review" ? "Cancel" : "Done"}</button
    >
    {#if view === "offer"}<button class="primary" disabled={busy} onclick={() => read("wave")}
        >Review setup</button
      >
    {:else if view === "review"}<button class="primary" disabled={busy || s.locked} onclick={confirm}
        >Import</button
      >{/if}
  </div>
</Dialog>
