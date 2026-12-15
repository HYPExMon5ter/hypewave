<script lang="ts">
  import { Cable, Download, LoaderCircle } from "@lucide/svelte"
  import { studio as s } from "./studio.svelte"

  let installer = $derived(s.cables?.installer)
</script>

{#if installer || s.cableMessage}
  <section class="usb-setup" aria-label="Windows cable setup">
    {#if installer && !s.cablePending}
      <div class="usb-heading">
        <Cable size={16} />
        <b>USBip {installer.version}</b>
        <span>{installer.architecture} · {(installer.bytes / 1_000_000).toFixed(1)} MB</span>
      </div>
      <p>
        HYPEWave downloads usbip-win2 from GitHub and verifies the installer. Windows asks for
        administrator approval to install the client and drivers.
      </p>
      <p class="hint">Verified publisher · Cloudyne Systems (Scheibling Consulting AB)</p>
      <p class="usb-important">
        <b>Finish recordings, calls and USB transfers first.</b> Setup briefly disconnects USB devices. Restart
        Windows when you’re ready.
      </p>
      <button class="primary" disabled={s.locked} onclick={() => s.installUsbip()}>
        <Download size={15} />{s.cableSetup === "error"
          ? "Retry USBip setup"
          : "Download and install USBip"}
      </button>
    {/if}
    {#if s.cableMessage}
      <div class="usb-message" class:warning={s.cableSetup === "error"} role="status">
        {#if s.cableSetup === "working"}<LoaderCircle class="spin" size={16} />{/if}
        <span>{s.cableMessage}</span>
      </div>
    {/if}
  </section>
{/if}

<style>
  .usb-setup {
    padding: 14px 16px;
    margin: 10px 0 14px;
    border: 1px solid #594a74;
    border-radius: 12px;
    background: #362e49;
    line-height: 1.5;
  }
  .usb-heading,
  .usb-message {
    display: flex;
    align-items: center;
    gap: 9px;
  }
  .usb-heading span {
    margin-left: auto;
    color: #d3cbe6;
    font-size: 12px;
  }
  .usb-message {
    overflow-wrap: anywhere;
    user-select: text;
  }
  button + .usb-message {
    margin-top: 12px;
  }
  .usb-important {
    color: #ffdda9;
  }
</style>
