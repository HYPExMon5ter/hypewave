<script lang="ts">
  import { onMount } from "svelte"
  import { Check, RefreshCw } from "@lucide/svelte"
  import Dialog from "./Dialog.svelte"
  import CableSetup from "./CableSetup.svelte"
  import { studio as s } from "./studio.svelte"
  import { usage } from "./usage.svelte"
  import { agent } from "./control.svelte"
  import { template, colors, icons } from "./model"
  import { groups, categories, target, type Category } from "./detection"
  let {
    section,
    close,
    files,
    setup,
  }: { section: string; close: () => void; files: () => void; setup: () => void } = $props()
  let p = $derived(s.profile)
  let ask = $state(false)
  let expanded = $state<Category | null>(null)
  let count = $state(1)
  onMount(async () => {
    if (section === "Virtual devices") {
      await s.checkCables()
      count = s.cables?.count || 1
    }
  })
</script>

<Dialog title={section} {close}>
  <div class="pref scroll">
    {#if section === "Auto-detect"}
      <label class="row"
        ><b>Automatically add apps</b><input type="checkbox" bind:checked={p.auto.enabled} /></label
      >
      <p class="hint">
        Check audio sessions every five seconds. Recognized apps join their channel when they play audio.
        Manual assignments take priority. Matching apps route automatically while HYPEWave is open.
      </p>
      {#if p.channels.some((c) => c.linked?.length)}
        <label class="row"
          >Only watch imported app names<input type="checkbox" bind:checked={p.auto.linkedOnly} /></label
        >
      {/if}
      {#each groups as g}
        {@const group = categories[g]}
        {@const rule = p.auto.rules[g]}
        {@const Icon = icons[group.kind]}
        {@const dest = target(p, g)}
        <div class="rule">
          <div class="rule-title">
            <Icon size={19} color={colors[group.kind]} />
            <button
              aria-expanded={expanded === g}
              onclick={() => (expanded = expanded === g ? null : g)}
            >
              <b>{group.title}</b><small class="ell">{group.examples}</small>
            </button>
            <select aria-label={group.title + " channel"} bind:value={rule.target}>
              <option value="">Auto · {dest?.name || "Choose a channel"}</option>
              {#each p.channels as c}<option value={c.uid}>{c.name}</option>{/each}
            </select>
            <input type="checkbox" aria-label={"Detect " + group.title} bind:checked={rule.enabled} />
          </div>
          {#if expanded === g}
            <label class="extra"
              >Also match these app names
              <input class="text" placeholder="Example.exe, Another app" bind:value={rule.names} />
            </label>
          {/if}
        </div>
      {/each}
      <p class="hint">
        Auto uses a matching channel, mix or cable name. Click a category name to add exact names before
        launching apps. Separate names with commas.
      </p>
      <label class="extra"
        >Never add automatically<input
          class="text"
          placeholder="App names to ignore"
          bind:value={p.auto.excluded}
        /></label
      >
      {#if p.auto.enabled}
        <h3>Detected now</h3>
        {#each s.detected.flatMap((ds, i) => ds.map((d) => [d.name, p.channels[i].name])) as match}
          <div class="row">
            <span class="ell">{match[0]}</span><Check size={15} /><small>{match[1]}</small>
          </div>
        {:else}<p class="hint">No matching apps yet.</p>{/each}
        {#each s.automationErrors as error}<p class="warning">{error}</p>{/each}
      {/if}
    {:else if section === "Virtual devices"}
      <h3>Connect to another app</h3>
      <p>
        Choose the playback side of a cable as a mix output. In OBS or your chat app, choose its
        recording side as the microphone.
      </p>
      <p class="hint">
        To bring audio into a channel instead, select the cable in the sending app and use its recording
        side as a channel source. Keep input and output cables separate to avoid feedback.
      </p>
      <div class="section-title">
        <h3>Temporary cables</h3>
        <button
          class="btn-icon"
          aria-label="Check availability"
          disabled={s.cableSetup === "working"}
          onclick={() => s.checkCables()}><RefreshCw size={15} /></button
        >
      </div>
      {#if s.cables}
        {#if !s.cablePending}<p>{s.cables.message}</p>{/if}
        <CableSetup />
        {#if !s.cablePending && (s.cables.supported || s.cables.count)}
          <p class="hint">
            {s.cables.count} requested this session. Check the device list after connecting. HYPEWave releases
            its cables on normal exit.
          </p>
          <div class="actions">
            <select aria-label="Cable count" bind:value={count}>
              {#each [0, 1, 2, 3, 4, 5] as i}<option value={i}
                  >{i === 0 ? "Remove all" : i + " cable" + (i === 1 ? "" : "s")}</option
                >{/each}
            </select>
            <button
              class="secondary"
              disabled={s.locked || count === s.cables.count}
              onclick={() => s.checkCables(count)}>Apply</button
            >
          </div>
          <p class="hint">Applying cable changes briefly reconnects the mixer.</p>
        {/if}
      {:else}<p class="hint">Checking availability…</p>{/if}
      <h3>Available outputs</h3>
      <p class="hint">
        Choose where to hear {p.mixes[p.listen].name}. To send a mix to an app, choose its output from
        the mix heading.
      </p>
      {#if s.outputError}<p class="warning" role="alert">{s.outputError}</p>{/if}
      {#each s.inventory.outputs as d}
        {@const owner = p.mixes.find((m) => m.devices.some((o) => o.id === d.id))}
        {@const selected = p.monitor?.id === d.id}
        <button
          class="row"
          class:chosen={selected}
          aria-pressed={selected}
          disabled={s.locked || !!owner}
          onclick={() => s.changeOutputs(p.listen, selected ? null : d)}
        >
          <span class="ell">{d.name}</span><small
            >{owner?.name ?? (selected ? "Stop monitoring" : "Listen here")}</small
          >
        </button>
      {:else}<p class="hint">No playback devices found.</p>{/each}
    {:else}
      <h3>Setup and backups</h3>
      <button class="row" onclick={files}>Import or export <small>Wave Link · HYPEWave</small></button>
      <button class="row" onclick={setup} disabled={s.locked}
        >Run setup wizard <small>Choose a layout</small></button
      >
      <h3>Workspace</h3>
      <label class="row">Compact mixer<input type="checkbox" bind:checked={p.compact} /></label>
      <label class="row">Collapse sidebar<input type="checkbox" bind:checked={p.collapsed} /></label>
      <p class="hint">
        Routing, auto-detection and levels save locally. Audio runs automatically until you close
        HYPEWave. Reconnect a manually assigned app after relaunching it.
      </p>
      <h3>Automation</h3>
      <label class="row"
        >Local agent control<input
          type="checkbox"
          checked={agent.enabled}
          disabled={agent.pending}
          onchange={(e) => agent.toggle(e.currentTarget.checked)}
        /></label
      >
      <p class="hint">
        Allow programs running as you to see mixer and app names, change routing and effects, and play
        pads. This permission stays on until you turn it off. Use HYPEWave --mcp or --control help. Close
        dialogs before editing.
      </p>
      {#if agent.error}<p class="warning">{agent.error}</p>{/if}
      <h3>Privacy</h3>
      <label class="row"
        >Share basic usage counts<input
          type="checkbox"
          checked={usage.choice !== "off"}
          onchange={(e) => usage.select(e.currentTarget.checked)}
        /></label
      >
      {#if usage.origin}
        <p class="hint">
          When enabled, the app sends a random install ID, OS family and version to {usage.origin} every 15
          minutes while open. No audio, names, apps, devices or settings. Turning this off stops check-ins
          and clears the local ID. Inactive records expire after 30 days.
        </p>
        {#if usage.choice === null}<button class="secondary" onclick={() => usage.select(true)}
            >Confirm sharing</button
          >{/if}
      {:else}
        <p class="hint">
          This build has no analytics server. No usage data leaves this computer. Your choice is saved
          separately from backups.
        </p>
      {/if}
      {#if usage.error}<p class="warning">{usage.error}</p>{/if}
      <h3>Audio engine</h3>
      <div class="row">Sample rate<small>48,000 Hz · stereo</small></div>
      <div class="row">Processing block<small>240 frames · 5 ms</small></div>
      <div class="row">Dropped frames<small>{s.status?.dropped ?? 0}</small></div>
      <div class="row">Buffer underruns<small>{s.status?.underruns ?? 0}</small></div>
      <div class="row">Device glitches<small>{s.status?.glitches ?? 0}</small></div>
      {#each s.inventory.warnings as message}<p class="warning">{message}</p>{/each}
      <h3>Reset</h3>
      {#if ask}
        <p>Remove saved routes, effects and automatic rules?</p>
        <div class="actions">
          <button class="secondary" onclick={() => (ask = false)}>Cancel</button><button
            class="danger"
            disabled={s.locked}
            onclick={() => {
              s.replaceProfile(template())
              close()
            }}>Reset mixer</button
          >
        </div>
      {:else}
        <button class="danger" disabled={s.locked} onclick={() => (ask = true)}
          >Restore default workspace</button
        >
      {/if}
      <p class="hint">HYPEWave 0.1.0</p>
    {/if}
  </div>
  <div class="bottom"><button class="primary" onclick={close}>Done</button></div>
</Dialog>
