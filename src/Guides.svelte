<script lang="ts">
  import {
    Check,
    BookOpen,
    Cable,
    WandSparkles,
    Undo2,
    Headphones,
    AudioLines,
    Radio,
    ArrowRight,
  } from "@lucide/svelte"
  import { apps, streamCheck, type BroadcastApp } from "./setup"
  import { studio as s } from "./studio.svelte"
  let {
    setup,
    undo,
    available,
    go,
    cables,
    listen,
    tutorial = $bindable(),
    tool = $bindable(),
  }: {
    setup: () => void
    undo: () => void
    available: boolean
    go: (page: "Mixer" | "Soundboard") => void
    cables: () => void
    listen: (fx: boolean) => void
    tutorial: string
    tool: BroadcastApp
  } = $props()
  let p = $derived(s.profile)
  let check = $derived(streamCheck(p))
  let mode = $state("auto")
  let live = $derived(check.live >= 0 ? p.mixes[check.live].devices[0]?.name : "")
  let vod = $derived(check.vod >= 0 ? p.mixes[check.vod].devices[0]?.name : "")
  let path = $derived(
    mode === "auto" ? (tool !== "Meld Studio" && live && vod ? "two" : vod ? "one" : "none") : mode
  )
  let complete = $state<boolean[]>([])
  let tasks = $derived.by(() => {
    if (tutorial === "App routing")
      return [
        [
          "Try direct capture",
          "Play audio in the app, open its channel in Mixer, then refresh Sources. Pick the app under Apps. This copies its audio. The original may still play through your speakers.",
        ],
        [
          "If app capture is unavailable",
          "On Windows 10 or when capture fails, use an installed virtual cable. In the source app’s audio settings, select the cable’s playback end. Leave the system default alone.",
        ],
        [
          "Use the recording end",
          "Remove the direct app source and exclude it from Auto-detect. Select the matching recording end under Inputs. With VB-CABLE the sending app uses CABLE Input and HYPEWave receives CABLE Output.",
        ],
        [
          "Check for echoes",
          "Send the channel to headphones at low volume. Never send it back into the same cable. For a call or broadcaster, use a different cable or an independent audio device.",
        ],
        [
          "After an app restarts",
          "If you used direct capture, refresh the channel’s Sources. Choose Reconnect when there’s one match. If there are several, remove the unavailable source and choose the right instance.",
        ],
      ]
    if (tutorial === "Everyday")
      return [
        [
          "Pick a source",
          "Click an input or a channel name in Mixer. Choose a microphone or a playing app. To try it silently, search for Test tone and leave all outputs empty.",
        ],
        [
          "Choose who hears it",
          "A row is a sound. A column is who hears it. Click an empty cell to connect them, then adjust its volume. Click the speaker to mute just that send.",
        ],
        [
          "Listen or share",
          "Choose headphones at the top or click a mix heading to send it to a device. Routes are active while HYPEWave is open. Use headphones with microphones to avoid feedback.",
        ],
        [
          "Add effects",
          "Click the small waveform at the end of the row. A gate can reduce quiet background noise. Compression evens out loud and soft speech.",
        ],
      ]
    if (tutorial === "Soundboard")
      return [
        [
          "Add a short sound",
          "Open Soundboard and choose Add sounds. Choose a local WAV, MP3, FLAC or Ogg Vorbis file up to one minute long.",
        ],
        [
          "Choose a channel",
          "Select SFX under Soundboard settings. In Mixer, connect SFX to your headphones or a call mix. A call app needs the recording side of the cable used by Call Mix.",
        ],
        [
          "Play a pad",
          "With the soundboard open, press 1–9 or click a pad. Stop all cuts off all pads. Switch off overlap for one at a time.",
        ],
        [
          "Share your sounds",
          "Choose Settings → Import or export → Soundboard only. Send the .hypewave file. A friend can open it and add pads without replacing their mixer.",
        ],
      ]
    const meld = tool === "Meld Studio"
    const split = path === "two" && !meld
    const native = path === "none"
    const source = native
      ? "Add the microphone, game and music as separate sources in " +
        tool +
        ". Use per-app capture if available. A single desktop capture cannot separate music."
      : split
        ? "In " +
          tool +
          ", add two Audio Input Capture sources. Name them Live and VOD. Choose the recording ends paired with " +
          (live || "the Live Mix output") +
          " and " +
          (vod || "the VOD Mix output") +
          ", respectively."
        : "Add the recording end of " +
          (vod || "the VOD Mix cable") +
          " as a mic input for voice and game. Add the music app separately in " +
          tool +
          ". Keep the full Live Mix out of this scene."
    const tracks = split
      ? "Check only track 1 for Live and only track 2 for VOD."
      : (native
          ? "Put your mic and game on tracks 1 and 2. "
          : "Put the voice and game input on both tracks 1 and 2. ") + "Put music on track 1 only."
    return [
      ["Connect your sources", source],
      [
        "Avoid duplicates",
        "Turn off any extra Desktop Audio or mic capture that also contains these sounds. Music leaking through a second input will be saved.",
      ],
      ...(meld
        ? [
            [
              "Exclude music in Meld",
              "In Audio Mixer, choose Edit on the music track and enable Exclude from VOD Track. Leave voice and game included. This applies across scenes.",
            ],
          ]
        : [
            [
              "Select Twitch",
              tool === "OBS Studio"
                ? "In Settings → Stream, select Twitch. In Output, enable Twitch VOD Track. In Simple mode you may need to enable custom encoder settings first. Use track 1 for live and 2 for VOD."
                : "In Streamlabs Desktop, choose Twitch as a destination. In Settings → Output, turn on Twitch VOD. Simple mode may require Advanced encoder settings. Choose track 2 for the replay.",
            ],
            [
              "Assign tracks",
              (tool === "OBS Studio"
                ? "Open the mixer gear → Advanced Audio Properties. "
                : "Open the mixer gear → Advanced Audio Options and find Stream Track. ") + tracks,
            ],
          ]),
      [
        "Run a private check",
        "Play music alone. Its meter should move in the live feed and stay quiet in the replay feed. Test with a short local multitrack recording. Listen to each track separately, then check that both contain your voice and game.",
      ],
    ]
  })
  function choose(value: string) {
    tutorial = value
    complete = []
  }
</script>

<section class="workspace guides">
  <div class="guide-head">
    <div>
      <h2>Set up your audio</h2>
      <p class="hint">Start with a layout or follow a guide at your own pace.</p>
    </div>
    <div class="actions">
      {#if available}<button class="secondary" disabled={s.locked} onclick={undo}
          ><Undo2 size={16} />Undo layout</button
        >{/if}
      <button class="primary" disabled={s.locked} onclick={setup}
        ><WandSparkles size={16} />Setup wizard</button
      >
    </div>
  </div>
  <div class="guide-tabs">
    {#each [{ name: "Everyday", Icon: Headphones }, { name: "App routing", Icon: Cable }, { name: "Soundboard", Icon: AudioLines }, { name: "Twitch & VOD", Icon: Radio }] as item}
      {@const Icon = item.Icon}
      <button class:highlight={tutorial === item.name} onclick={() => choose(item.name)}
        ><Icon size={17} />{item.name}</button
      >
    {/each}
  </div>
  <div class="guide-columns">
    <div class="lesson">
      <div class="section-title">
        <h2>
          {tutorial === "Twitch & VOD"
            ? "Different audio for your replay"
            : tutorial === "Everyday"
              ? "Your first mix"
              : tutorial === "App routing"
                ? "Route one app"
                : "Play and share clips"}
        </h2>
        <small>{complete.filter(Boolean).length} of {tasks.length}</small>
      </div>
      {#if tutorial === "Twitch & VOD"}
        <label class="setup-field"
          >Streaming app<select
            bind:value={tool}
            onchange={() => {
              mode = "auto"
              complete = []
            }}
          >
            {#each apps as name}<option>{name}</option>{/each}
          </select></label
        >
        <label class="setup-field"
          >Connection<select bind:value={mode} onchange={() => (complete = [])}>
            <option value="auto"
              >Suggested · {path === "two"
                ? "two cables"
                : path === "one"
                  ? "one cable"
                  : "no cables"}</option
            >
            {#if tool !== "Meld Studio"}<option value="two">Two separate mixes</option>{/if}
            <option value="one">One cable plus music app</option>
            <option value="none">Separate sources in {tool}</option>
          </select></label
        >
      {/if}
      {#each tasks as task, i}
        <button
          class="task"
          class:checked={complete[i]}
          aria-pressed={!!complete[i]}
          onclick={() => (complete[i] = !complete[i])}
        >
          <span
            >{#if complete[i]}<Check size={15} />{:else}{i + 1}{/if}</span
          >
          <span><b>{task[0]}</b><small>{task[1]}</small></span>
        </button>
      {/each}
    </div>
    <div class="guide-aside">
      {#if tutorial === "Twitch & VOD"}
        <h3>Routing check</h3>
        {#if check.vod < 0 || check.live < 0}
          <p class="hint">
            Choose Stream on Twitch in the wizard to create Personal, Live and VOD mixes.
          </p>
        {:else}
          {#each [check.live, check.vod] as i}
            <div class="summary-mix">
              <b>{p.mixes[i].name}</b>
              <small>{p.mixes[i].devices.map((d) => d.name).join(", ") || "No dedicated output"}</small>
              <small
                >{p.channels
                  .filter((c) => c.sends[i] && !c.sends[i]?.mute && !c.level.mute)
                  .map((c) => c.name)
                  .join(", ") || "No active sends"}</small
              >
            </div>
          {/each}
          {#if check.included.length}
            <p class="warning">Music has a route to the VOD mix.</p>
            <button
              class="secondary"
              onclick={() => check.included.forEach((c) => (c.sends[check.vod] = null))}
              >Disconnect music</button
            >
          {:else if check.music.length}<p class="enabled">Music channel excluded from VOD</p>{/if}
          <p class="hint">
            This checks HYPEWave routes only. Twitch and {tool} settings need to be checked separately.
          </p>
        {/if}
        <button class="secondary" onclick={cables}>Virtual devices</button>
        <p class="hint">
          Only broadcast music you have permission to use. A separate replay track does not grant live
          music rights.
        </p>
      {:else if tutorial === "App routing"}
        <Cable size={22} />
        <h3>Choose one path</h3>
        <p class="hint">
          An app and its cable can carry the same audio. Keep only one of them on your channel.
        </p>
        <button class="secondary" onclick={() => listen(false)}>Choose a source</button>
        <button class="secondary" onclick={cables}>Virtual devices</button>
      {:else if tutorial === "Everyday"}
        <BookOpen size={22} />
        <h3>Try it now</h3>
        <button class="secondary" onclick={() => listen(false)}>Choose a source</button>
        <button class="secondary" onclick={() => listen(true)}>Open effects</button>
        <p class="hint">
          Select Auto-detect to add recognized apps when they start playing. App capture leaves original
          playback active.
        </p>
      {:else}
        <h3>Your soundboard</h3>
        <p class="hint">{s.clips.length} of 32 pads used. The board holds five minutes of audio.</p>
        <button class="secondary" onclick={() => go("Soundboard")}
          >Open soundboard<ArrowRight size={14} /></button
        >
      {/if}
      <button class="quiet" onclick={() => go("Mixer")}>Open mixer<ArrowRight size={14} /></button>
    </div>
  </div>
</section>
