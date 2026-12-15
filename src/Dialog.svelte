<script lang="ts">
  import { onMount, type Snippet } from "svelte"
  import { X } from "@lucide/svelte"
  import { studio as s } from "./studio.svelte"
  let {
    title,
    close,
    children,
    wide = false,
  }: { title: string; close: () => void; children: Snippet; wide?: boolean } = $props()
  let dialog: HTMLDialogElement
  onMount(() => {
    dialog.showModal()
  })
</script>

<dialog
  bind:this={dialog}
  oncancel={(e) => {
    e.preventDefault()
    close()
  }}
  aria-label={title}
  class:wide
>
  <div class="dialog-head">
    <h2>{title}</h2>
    <button class="btn-icon" aria-label="Close" onclick={close}><X size={20} /></button>
  </div>
  {#if s.error}<div class="notice" role="alert">
      {s.error}<button class="btn-icon" aria-label="Dismiss" onclick={() => (s.error = "")}
        ><X size={15} /></button
      >
    </div>{/if}
  {@render children()}
</dialog>
