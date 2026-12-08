<!-- Progress as an instrument: a ruler with a waveform track. Bars left of the
     playhead are archived. Drawn in whole pixels so every line stays sharp. -->
<script lang="ts">
  let { pct = 0, indeterminate = false, paused = false }: { pct?: number; indeterminate?: boolean; paused?: boolean } = $props();

  let w = $state(0);
  const LABEL = 12;
  const BASE = 29;
  const TRACK = 40;
  const HEIGHT = BASE + 1 + TRACK;
  const MID = BASE + 1 + TRACK / 2;
  const PITCH = 5;

  const rnd = (i: number) => {
    const x = Math.sin(i * 12.9898 + 78.233) * 43758.5453;
    return x - Math.floor(x);
  };

  const bars = $derived.by(() => {
    const n = Math.max(0, Math.floor((w - 2) / PITCH));
    return Array.from({ length: n }, (_, i) => {
      const env = (0.35 + 0.65 * (0.5 + 0.5 * Math.sin(i * 0.07))) * (0.62 + 0.38 * Math.sin(i * 0.023 + 1));
      const amp = Math.min(1, Math.max(0.06, env * (0.3 + 0.7 * rnd(i))));
      const h = Math.max(2, 2 * Math.round((amp * (TRACK - 8)) / 2));
      return { x: 2 + i * PITCH, y: MID - h / 2, h };
    });
  });

  const ticks = $derived.by(() =>
    Array.from({ length: 51 }, (_, i) => ({
      x: Math.round((i / 50) * (w - 1)) + 0.5,
      big: i % 5 === 0,
      label: i % 5 === 0 ? String(i * 2) : '',
      anchor: i === 0 ? 'start' : i === 50 ? 'end' : 'middle',
    })),
  );

  const clamped = $derived(Math.min(100, Math.max(0, pct)));
  const head = $derived(Math.round((clamped / 100) * (w - 1)));
</script>

<div
  class="meter"
  class:paused
  class:indeterminate
  bind:clientWidth={w}
  role="progressbar"
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={indeterminate ? undefined : Math.floor(clamped)}
>
  {#if w}
    <svg width={w} height={HEIGHT} viewBox="0 0 {w} {HEIGHT}" aria-hidden="true">
      <g class="labels">
        {#each ticks as t}{#if t.label}<text x={t.x} y={LABEL} text-anchor={t.anchor}>{t.label}</text>{/if}{/each}
      </g>
      <g shape-rendering="crispEdges">
        {#if !indeterminate}<rect class="region" x="0" y={BASE + 1} width={head} height={TRACK} />{/if}
        <line class="base" x1="0" y1={BASE + 0.5} x2={w} y2={BASE + 0.5} />
        {#each ticks as t}
          <line class="tick" x1={t.x} y1={BASE} x2={t.x} y2={BASE - (t.big ? 11 : 5)} />
        {/each}
        {#each bars as b}
          <rect class="bar" class:on={!indeterminate && b.x + 2 <= head} x={b.x} y={b.y} width="2" height={b.h} />
        {/each}
        {#if !indeterminate}
          <rect class="head" x={Math.max(0, head - 1)} y={BASE - 15} width="2" height={TRACK + 16} />
          <rect class="head" x={Math.max(0, head - 4)} y={BASE - 19} width="8" height="6" />
        {/if}
      </g>
    </svg>
    {#if indeterminate}<div class="sweep" style="top:{BASE + 1}px;height:{TRACK}px"></div>{/if}
  {/if}
</div>

<style>
  .meter {
    position: relative;
    height: 70px;
    overflow: hidden;
  }
  svg {
    display: block;
  }
  .labels text {
    font-size: 10.5px;
    font-weight: 500;
    fill: var(--muted);
    font-variant-numeric: tabular-nums;
  }
  .base,
  .tick {
    stroke: var(--ink);
    stroke-width: 1;
  }
  .region {
    fill: var(--accent-soft);
  }
  .bar {
    fill: var(--line-2);
  }
  .bar.on {
    fill: var(--accent);
  }
  .head {
    fill: var(--accent);
  }
  .paused .region {
    fill: var(--well);
  }
  .paused .bar.on,
  .paused .head {
    fill: var(--muted);
  }
  .sweep {
    position: absolute;
    left: 0;
    width: 16%;
    background: var(--accent);
    opacity: 0.16;
    animation: sweep 1.8s var(--ease) infinite;
  }
  @keyframes sweep {
    from {
      transform: translateX(-100%);
    }
    to {
      transform: translateX(625%);
    }
  }
</style>
