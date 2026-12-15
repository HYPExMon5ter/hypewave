<script lang="ts">
  import { AudioLines, Play, Square, Trash2, Plus } from "@lucide/svelte"
  import { studio as s } from "./studio.svelte"
  import { board } from "./model"
  let p = $derived(s.profile)
  let index = $derived(p.channels.findIndex((c) => c.devices.some((d) => d.id === board.id)))
  async function assign(i: number, select: HTMLSelectElement) {
    const old = index
    if (old === i) return
    if (
      old >= 0 &&
      !(await s.changeSources(
        old,
        p.channels[old].devices.filter((d) => d.id !== board.id)
      ))
    ) {
      select.value = String(old)
      return
    }
    if (i >= 0 && !(await s.changeSources(i, [...p.channels[i].devices, board]))) {
      select.value = "-1"
    }
  }
  function key(e: KeyboardEvent) {
    if (
      e.repeat ||
      e.altKey ||
      e.ctrlKey ||
      e.metaKey ||
      document.querySelector("dialog") ||
      e.target instanceof HTMLSelectElement
    )
      return
    const clip = s.clips[Number(e.key) - 1]
    if (clip && /^[1-9]$/.test(e.key)) void s.play(clip.id)
  }
</script>

<svelte:window onkeydown={key} />
<section class="workspace sounds">
  {#if s.clips.length}
    <div class="pads">
      {#each s.clips as clip, i (clip.id)}
        <div class="pad" class:playing={s.status?.clips.includes(clip.id)}>
          <button class="play" onclick={() => s.play(clip.id)}
            ><Play size={24} fill="currentColor" /><b class="ell">{clip.name}</b><small
              >{i < 9 ? "Key " + (i + 1) + " · " : ""}{clip.seconds.toFixed(1)}s</small
            ></button
          >
          <button
            class="btn-icon"
            title="Remove sound"
            aria-label={"Remove " + clip.name}
            onclick={() => s.removeClip(clip.id)}><Trash2 size={15} /></button
          >
        </div>
      {/each}
    </div>
  {:else}
    <div class="blank">
      <AudioLines size={49} />
      <h2>Add your first sounds</h2>
      <p>Choose WAV, MP3, FLAC or Ogg clips up to one minute long.</p>
      <button class="secondary" onclick={() => s.importClip()}><Plus size={16} />Add sounds</button>
    </div>
  {/if}
  <div class="board-settings">
    <h2>Soundboard settings</h2>
    <h3>Channel</h3>
    <select
      aria-label="Soundboard channel"
      disabled={s.locked}
      value={index}
      onchange={(e) => assign(Number(e.currentTarget.value), e.currentTarget)}
    >
      <option value={-1}>Unassigned</option>
      {#each p.channels as c, i}<option value={i}>{c.name}</option>{/each}
    </select>
    <label class="row">Allow overlap<input type="checkbox" bind:checked={p.overlap} /></label>
    <button class="secondary" disabled={!s.running} onclick={() => s.play(null)}
      ><Square size={13} />Stop all</button
    >
    <p class="hint">
      While mixing, click a pad or press 1–9 in this view. Clips save locally. You can share a board from
      Settings → Import or export.
    </p>
  </div>
</section>
