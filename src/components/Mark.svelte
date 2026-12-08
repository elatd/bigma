<!-- The Bigma mark: a design frame (#) on a dial. The dial turns while
     working, and the frame becomes a check once the work is safe. -->
<script lang="ts">
  let { size = 120, mode = 'idle' }: { size?: number; mode?: 'idle' | 'working' | 'safe' | 'warn' } = $props();

  const ticks = $derived.by(() => {
    const count = size >= 90 ? 60 : 36;
    const major = count / 12;
    return Array.from({ length: count }, (_, i) => {
      const a = (i / count) * Math.PI * 2;
      const big = i % major === 0;
      const r1 = big ? 32 : 35;
      const r2 = 40;
      return { x1: 50 + Math.sin(a) * r1, y1: 50 - Math.cos(a) * r1, x2: 50 + Math.sin(a) * r2, y2: 50 - Math.cos(a) * r2, big };
    });
  });
</script>

<svg class="mark {mode}" width={size} height={size} viewBox="0 0 100 100" aria-hidden="true">
  <rect class="base" width="100" height="100" rx="22" />
  <g class="dial">
    {#each ticks as t}
      <line x1={t.x1} y1={t.y1} x2={t.x2} y2={t.y2} class:big={t.big} vector-effect="non-scaling-stroke" />
    {/each}
  </g>
  <circle class="disc" cx="50" cy="50" r="26" />
  <g class="glyph">
    {#if mode === 'safe'}
      <path class="draw" d="M39 51 L47 59 L62 42" />
    {:else if mode === 'warn'}
      <path class="draw" d="M50 38 V53" />
      <path d="M50 61.6 V62" />
    {:else}
      <path d="M44.5 38 V62 M55.5 38 V62 M38 44.5 H62 M38 55.5 H62" />
    {/if}
  </g>
</svg>

<style>
  .mark {
    flex: none;
    display: block;
  }
  .base {
    fill: var(--accent);
  }
  .warn .base {
    fill: var(--ink);
  }
  .dial {
    transform-origin: 50px 50px;
  }
  .dial line {
    stroke: rgba(255, 255, 255, 0.45);
    stroke-width: 1;
  }
  .dial line.big {
    stroke: #fff;
  }
  .working .dial {
    animation: spin 12s linear infinite;
  }
  .disc {
    fill: #fff;
  }
  .glyph {
    fill: none;
    stroke: var(--ink);
    stroke-width: 4.2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .draw {
    stroke-dasharray: 40;
    stroke-dashoffset: 40;
    animation: draw 0.7s 0.25s var(--ease) forwards;
  }
  @keyframes draw {
    to {
      stroke-dashoffset: 0;
    }
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
