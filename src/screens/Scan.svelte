<script lang="ts">
  import { fade, fly, scale } from 'svelte/transition';
  import Icon from '../components/Icon.svelte';
  import { num } from '../lib/format';
  import { A, ui } from '../lib/store.svelte';

  const p = $derived(ui.scanProgress);
  const steps = $derived(p?.steps ?? []);
  const thumbs = $derived((p?.thumbnails ?? []).slice(0, 24));
</script>

<section class="scan">
  <div class="left">
    <h1>Looking through your Figma<span class="dots"><i>.</i><i>.</i><i>.</i></span></h1>
    <p class="lead">Finding every team, folder and file you have access to. This only reads the list of files — it doesn’t download anything yet.</p>

    <ul class="steps">
      {#if !steps.length}
        <li class="running" in:fade><span class="st"><span class="spinner"></span></span><div><b>Connecting to Figma</b></div></li>
      {/if}
      {#each steps as s (s.id)}
        <li class={s.status} in:fly={{ y: 10, duration: 260 }}>
          <span class="st">
            {#if s.status === 'running'}<span class="spinner"></span>
            {:else if s.status === 'done'}<span class="ok" in:scale={{ duration: 220, start: 0.5 }}><Icon name="check" size={13} /></span>
            {:else}<span class="warn"><Icon name="alert" size={13} /></span>{/if}
          </span>
          <div>
            <b>{s.label}</b>
            {#if s.detail}<span>{s.detail}</span>{/if}
          </div>
        </li>
      {/each}
    </ul>

    <div class="counts">
      <div><b>{num(p?.files)}</b><span>files found</span></div>
      <div><b>{num(p?.folders)}</b><span>folders</span></div>
      <div><b>{num(p?.teams)}</b><span>teams</span></div>
    </div>

    <button class="btn stop" onclick={() => A().pause()}>Stop</button>
  </div>

  <div class="mosaic" aria-hidden="true">
    {#each thumbs as t, i (t + i)}
      <div class="tile" in:fly={{ y: 16, duration: 360, delay: (i % 3) * 50 }}>
        <img src={t} alt="" loading="lazy" onerror={(e) => ((e.currentTarget as HTMLImageElement).style.visibility = 'hidden')} />
      </div>
    {/each}
    {#if !thumbs.length}
      {#each Array(9) as _, i}<div class="tile ghost" style="animation-delay:{i * 0.12}s"></div>{/each}
    {/if}
  </div>
</section>

<style>
  .scan {
    height: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    gap: 48px;
    padding: 30px 56px 36px;
    align-items: center;
  }
  h1 {
    font-size: 38px;
    line-height: 1.05;
  }
  .dots i {
    font-style: normal;
    animation: blink 1.4s infinite;
  }
  .dots i:nth-child(2) {
    animation-delay: 0.2s;
  }
  .dots i:nth-child(3) {
    animation-delay: 0.4s;
  }
  @keyframes blink {
    0%,
    100% {
      opacity: 0.2;
    }
    40% {
      opacity: 1;
    }
  }
  .lead {
    color: var(--muted);
    margin: 10px 0 22px;
    font-size: 14.5px;
    max-width: 460px;
  }
  .steps {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    gap: 12px;
  }
  .steps li {
    display: flex;
    gap: 12px;
    align-items: flex-start;
  }
  .steps li > div {
    display: flex;
    flex-direction: column;
    font-size: 13px;
    color: var(--muted);
  }
  .steps b {
    color: var(--ink);
    font-size: 14.5px;
    font-weight: 600;
  }
  .st {
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    flex: none;
    margin-top: 1px;
  }
  .ok,
  .warn {
    width: 20px;
    height: 20px;
    border-radius: 5px;
    display: grid;
    place-items: center;
    background: var(--accent);
    color: #fff;
  }
  .warn {
    background: var(--warn-bg);
    color: var(--warn);
  }
  .counts {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    margin-top: 28px;
    border-top: 1px solid var(--ink);
  }
  .counts div {
    display: flex;
    flex-direction: column;
    padding: 12px 16px 0;
  }
  .counts div:first-child {
    padding-left: 0;
  }
  .counts div + div {
    border-left: 1px solid var(--line-2);
  }
  .counts b {
    font-size: 36px;
    line-height: 1.1;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    letter-spacing: -0.04em;
  }
  .counts span {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--faint);
  }
  .stop {
    margin-top: 24px;
  }
  .mosaic {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 10px;
    align-content: center;
    max-height: 100%;
    overflow: hidden;
    mask-image: linear-gradient(180deg, transparent 0%, #000 10%, #000 90%, transparent 100%);
    padding: 20px 0;
  }
  .tile {
    aspect-ratio: 4 / 3;
    border-radius: 6px;
    overflow: hidden;
    background: var(--surface);
    border: 1px solid var(--line-2);
  }
  .tile img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .ghost {
    animation: pulse 1.8s ease-in-out infinite;
  }
  @keyframes pulse {
    50% {
      background: var(--well);
    }
  }
</style>
