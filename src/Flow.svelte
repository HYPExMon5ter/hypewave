<script lang="ts">
  import { ArrowRight, Headphones, Plus, Plug, VolumeX } from "@lucide/svelte"
  import { studio as s } from "./studio.svelte"
  import { colors, icons, outputs, type Kind } from "./model"
  let { open }: { open: (index: number, output?: boolean) => void } = $props()
  let p = $derived(s.profile)
  let selected = $state("")
  type Node = { id: string; name: string; kind: Kind; index: number; empty?: boolean; muted?: boolean }
  type Edge = { from: string; to: string; muted: boolean; group: number }
  let graph = $derived.by(() => {
    const cols: Node[][] = [[], [], [], []],
      edges: Edge[] = []
    p.channels.forEach((c, i) => {
      cols[1].push({ id: "c" + i, name: c.name, kind: c.kind, index: i, muted: c.level.mute })
      s.devices(c).forEach((d) => {
        cols[0].push({ id: d.id, name: d.name, index: i, kind: c.kind })
        edges.push({ from: d.id, to: "c" + i, muted: c.level.mute, group: 0 })
      })
      c.sends.forEach((send, j) => {
        if (send)
          edges.push({
            from: "c" + i,
            to: "m" + j,
            group: 1,
            muted: c.level.mute || send.mute || p.mixes[j].level.mute,
          })
      })
    })
    p.mixes.forEach((m, i) => {
      cols[2].push({ id: "m" + i, name: m.name, kind: m.kind, index: i, muted: m.level.mute })
      const out = outputs(p, i)
      if (!out.length)
        cols[3].push({ id: "add" + i, name: "Add output", kind: m.kind, index: i, empty: true })
      out.forEach((d) => {
        cols[3].push({ id: "out" + d.id, name: d.name, kind: "speaker", index: i })
        edges.push({ from: "m" + i, to: "out" + d.id, muted: m.level.mute, group: 2 })
      })
    })
    const height = Math.max(...cols.map((col) => col.length), 5) * 64
    const pos = new Map<string, number>()
    cols.forEach((col) => col.forEach((node, i) => pos.set(node.id, (height * (i + 0.5)) / col.length)))
    return { cols, edges, pos, height }
  })
  let connected = $derived.by(() => {
    const ids = new Set([selected])
    for (let j = 0; j <= 2; j++)
      for (const e of graph.edges) if (e.group === j && ids.has(e.from)) ids.add(e.to)
    for (let j = 2; j >= 0; j--)
      for (const e of graph.edges)
        if (e.group === j && ids.has(e.to) && (e.to === selected || !ids.has(e.from))) {
          // Explore parents of the selected node only, so a sibling does not light up.
          if (graph.cols.slice(j + 1).some((col) => col.some((n) => n.id === selected))) ids.add(e.from)
        }
    return ids
  })
  const hues = ["#58bfff", "#cc7bf8", "#56dfbf"]
</script>

<section class="workspace flow">
  <p class="hint">Select a source, channel or mix to trace its audio. Select it again to edit.</p>
  <div class="flow-grid">
    {#each ["Inputs", "Channels", "Mixes", "Outputs"] as title}
      <h3>{title}</h3>
    {/each}
  </div>
  <div class="flow-grid" style:height={graph.height + "px"}>
    <svg
      width="100%"
      height={graph.height}
      viewBox={"0 0 1000 " + graph.height}
      preserveAspectRatio="none"
      aria-hidden="true"
    >
      {#each graph.edges as e}
        {@const start = e.group * 266.667 + 199}
        {@const a = graph.pos.get(e.from)}
        {@const b = graph.pos.get(e.to)}
        <path
          d={"M" +
            start +
            " " +
            a +
            " C" +
            (start + 34) +
            " " +
            a +
            "," +
            (start + 34) +
            " " +
            b +
            "," +
            (start + 69) +
            " " +
            b}
          stroke={e.muted ? "#737781" : hues[e.group]}
          stroke-width="2"
          fill="none"
          opacity={(selected && !connected.has(e.from)) || (selected && !connected.has(e.to))
            ? 0.1
            : 0.85}
          stroke-dasharray={e.muted ? "4 4" : "none"}
        />
      {/each}
    </svg>
    {#each graph.cols as col, k}
      <div class="flow-col">
        {#each col as node}
          {@const Icon = icons[node.kind]}
          <button
            class="flow-node"
            class:highlight={selected === node.id}
            class:dim={selected && !connected.has(node.id)}
            title={node.name}
            onclick={() => {
              if (node.empty || selected === node.id) {
                selected = ""
                open(node.index, k >= 2)
              } else selected = node.id
            }}
          >
            {#if node.empty}<Plus size={16} />{:else if node.muted}<VolumeX
                size={17}
              />{:else if k === 0}<Plug size={16} />
            {:else if k === 3}<Headphones size={16} />{:else}<Icon
                size={17}
                color={colors[node.kind]}
              />{/if}
            <span class="ell">{node.name}</span>
          </button>
        {/each}
      </div>
    {/each}
  </div>
  <div class="legend">
    {#each ["Input", "Send", "Output"] as text, i}<ArrowRight size={17} color={hues[i]} />{text}{/each}
    {#if selected}<button class="quiet" onclick={() => (selected = "")}>Show all</button>{/if}
  </div>
</section>
