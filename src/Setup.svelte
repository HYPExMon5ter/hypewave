<script lang="ts">
  import { Check, ChevronRight, ChevronLeft, Minus, Info } from "@lucide/svelte"
  import { type Device, type Profile, icons, colors } from "./model"
  import { type Mode, type Selection, type BroadcastApp, options, apps, preset } from "./setup"
  import { studio as s } from "./studio.svelte"
  import Dialog from "./Dialog.svelte"
  import CableSetup from "./CableSetup.svelte"

  let {
    apply,
    close,
    initial,
  }: {
    apply: (p: Profile, mode: Mode, app: BroadcastApp) => void
    close: () => void
    initial: boolean
  } = $props()
  let page = $state(0)
  let mode = $state<Mode>("everyday")
  let app = $state<BroadcastApp>("OBS Studio")
  function clean(): Selection {
    return { mic: null, monitor: null, game: null, music: null, live: null, vod: null }
  }
  let d = $state(clean())
  let preview = $derived(preset(mode, d))
  function selectMode(value: Mode) {
    mode = value
    d = clean()
    page = 1
  }
  let picks = $derived(mode === "stream" ? [d.live, d.vod].filter(Boolean).length : 0)
</script>

{#snippet choose(label: string, key: keyof Selection, devices: Device[], empty = "Choose later")}
  <label class="setup-field">
    <span>{label}</span>
    <select
      aria-label={label}
      value={d[key]?.id ?? ""}
      onchange={(e) => {
        d[key] = devices.find((a) => a.id === e.currentTarget.value) ?? null
      }}
    >
      <option value="">{empty}</option>
      {#each devices as item}
        <option
          value={item.id}
          disabled={Object.entries(d).some(([k, v]) => k !== key && v?.id === item.id)}
          >{item.name}{item.default ? " · Default" : ""}</option
        >
      {/each}
    </select>
  </label>
{/snippet}
<Dialog title={page === 0 ? "Set up HYPEWave" : options[mode].title} {close}>
  <div class="scroll pref setup">
    <div class="steps">
      {#each ["Choose a layout", "Connect", "Review"] as name, i}
        <span class:now={i === page}><b>{i + 1}</b>{name}</span>{#if i !== 2}<i></i>{/if}
      {/each}
    </div>
    {#if page === 0}
      <h2>What would you like to do?</h2>
      <p class="hint">
        Choose a starting layout. You can change every route later or skip straight to the mixer.
      </p>
      {#each Object.entries(options) as [key, value]}
        {@const Icon = icons[value.kind]}
        <button class="choice" onclick={() => selectMode(key as Mode)}>
          <span class="tile" style:background={colors[value.kind]}><Icon size={22} /></span>
          <span><b>{value.title}</b><small>{value.description}</small></span>
          <ChevronRight size={17} />
        </button>
      {/each}
      <p class="hint">
        Audio runs while HYPEWave is open. Your selections go live when you use this layout. Start with
        low headphone volume.
      </p>
    {:else if page === 1}
      <h2>Connect what you have</h2>
      <p class="hint">Everything here is optional. Leave a device blank to try the meters in silence.</p>
      {#if mode === "stream"}
        <label class="setup-field"
          ><span>Streaming app</span><select bind:value={app}>
            {#each apps as name}<option>{name}</option>{/each}
          </select></label
        >
      {/if}
      {#if mode !== "pads"}
        {@render choose("Microphone", "mic", s.inventory.inputs)}
        {@render choose("Music app", "music", s.inventory.apps)}
        {@render choose("Game", "game", s.inventory.apps)}
        <div class="section-title">
          <small>Missing an app? Play audio in it first.</small><button
            class="quiet"
            disabled={s.scanning}
            onclick={() => s.refresh()}>Refresh</button
          >
        </div>
      {/if}
      {@render choose("Headphones", "monitor", s.inventory.outputs, "No monitoring")}
      {#if mode === "stream"}
        {#if app !== "Meld Studio"}
          {@render choose("Live output", "live", s.inventory.outputs, "Choose a virtual cable later")}
        {/if}
        {@render choose(
          app === "Meld Studio" ? "Voice and game output" : "VOD output",
          "vod",
          s.inventory.outputs,
          "Choose a virtual cable later"
        )}
      {:else}
        {@render choose("Call output", "live", s.inventory.outputs, "Choose a virtual cable later")}
      {/if}
      <p class="hint">
        A virtual cable sends a mix to another app like a microphone. Choose a different cable for each
        mix. Apps still play on their original device, so leave monitoring off if you hear an echo.
      </p>
      <CableSetup />
    {:else}
      <h2>Here’s where your audio will go</h2>
      <p class="hint">
        Each checkmark sends the row to that mix. Choose a mix heading in the mixer to connect an output
        later.
      </p>
      <table class="review">
        <thead
          ><tr
            ><th>Source</th>{#each preview.mixes as m}<th>{m.name}</th>{/each}</tr
          ></thead
        >
        <tbody
          >{#each preview.channels as c}
            {@const Icon = icons[c.kind]}
            <tr
              ><th><span><Icon color={colors[c.kind]} size={16} />{c.name}</span></th>
              {#each c.sends as send}
                <td
                  >{#if send}<Check size={17} aria-label="Included" />{:else}<Minus
                      size={14}
                      aria-label="Excluded"
                    />{/if}</td
                >
              {/each}
            </tr>
          {/each}</tbody
        >
      </table>
      {#if mode === "stream"}
        <p>
          VOD means the replay saved on Twitch. Keep music on its own channel. Sound picked up by your
          game or mic will still reach the replay.
        </p>
        <p class="hint">
          {picks ? "Review the cable assignments" : "No broadcast cables chosen."} Guides will show the next
          steps for {app}. HYPEWave leaves your streaming app unchanged.
        </p>
      {:else if mode === "pads"}
        <p class="hint">
          Next, choose Add sounds and pick a clip. Any call output you selected receives soundboard clips
          only.
        </p>
      {:else}
        <p class="hint">
          Call Mix includes your microphone and soundboard. Share it by selecting its cable as your
          microphone in a call.
        </p>
      {/if}
      {#if !initial}<p class="hint warning">
          <Info size={13} /> Applying this layout replaces current routes and turns off auto-detection. You
          can undo this in Guides.
        </p>{/if}
    {/if}
  </div>
  <div class="bottom">
    {#if page > 0}<button class="secondary" onclick={() => page--}><ChevronLeft size={14} />Back</button
      >{/if}
    <div class="spacer"></div>
    <button class="quiet" onclick={close}>{initial ? "Skip setup" : "Cancel"}</button>
    {#if page === 1}
      <button
        class="primary"
        onclick={() => {
          if (app === "Meld Studio" && mode === "stream") d.live = null
          page = 2
        }}>Review layout<ChevronRight size={14} /></button
      >
    {:else if page === 2}
      <button class="primary" disabled={s.locked} onclick={() => apply(preview, mode, app)}
        >Use this layout<Check size={15} /></button
      >
    {/if}
  </div>
</Dialog>
