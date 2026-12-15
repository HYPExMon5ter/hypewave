<script lang="ts">
  import { Volume2, VolumeX } from "@lucide/svelte"
  import { meter, db, type Level, type Peak } from "./model"
  let {
    level,
    name,
    peak,
    change,
  }: {
    level: Level
    name: string
    peak?: Peak
    change: (v: Level) => void
  } = $props()
  let value = $derived(db(level.gain))
</script>

<div class="fader" class:muted={level.mute}>
  <button
    class="btn-icon mute"
    aria-label={(level.mute ? "Unmute " : "Mute ") + name}
    aria-pressed={level.mute}
    title={level.mute ? "Unmute" : "Mute"}
    onclick={() => change({ ...level, mute: !level.mute })}
  >
    {#if level.mute}<VolumeX size={17} />{:else}<Volume2 size={17} />{/if}
  </button>
  <div class="rail" title={value + " · Double-click to reset"}>
    <div class="tracks">
      <i style:width={meter(peak?.[0] ?? 0) + "%"}></i>
      <i style:width={meter(peak?.[1] ?? 0) + "%"}></i>
    </div>
    <input
      type="range"
      aria-label={name + " volume"}
      aria-valuetext={value}
      min="0"
      max="1.5"
      step="0.01"
      value={level.gain}
      oninput={(e) => change({ ...level, gain: e.currentTarget.valueAsNumber })}
      ondblclick={() => change({ ...level, gain: 1 })}
    />
    <span class="readout">{value}</span>
  </div>
</div>
