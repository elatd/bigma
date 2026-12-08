<script lang="ts">
  import { onDestroy } from 'svelte';
  import { fly, scale } from 'svelte/transition';
  import { flip } from 'svelte/animate';
  import Icon from '../components/Icon.svelte';
  import FolderSizes from '../components/FolderSizes.svelte';
  import Mark from '../components/Mark.svelte';
  import Meter from '../components/Meter.svelte';
  import { bytes, countdown, duration, num } from '../lib/format';
  import { A, pause, refresh, startArchive, ui } from '../lib/store.svelte';

  const p = $derived(ui.progress);
  const running = $derived(ui.snap?.running === 'archive' || ui.snap?.running === 'scan');
  const paused = $derived(ui.paused && !running);
  const scanning = $derived(ui.snap?.running === 'scan' || (running && !p));
  const pct = $derived(p ? Math.min(100, Math.max(0, p.percent)) : 0);
  const cur = $derived(p?.current?.[0]);
  const groups = $derived(ui.snap?.scan?.groups ?? []);

  let now = $state(Date.now());
  const tick = setInterval(() => (now = Date.now()), 1000);
  let refreshing = false;
  const sizePoll = setInterval(async () => {
    if (refreshing || ui.view !== 'archiving' || ui.snap?.running !== 'archive') return;
    refreshing = true;
    try { await refresh(); } finally { refreshing = false; }
  }, 5000);
  onDestroy(() => { clearInterval(tick); clearInterval(sizePoll); });

  const title = $derived.by(() => {
    if (paused) return 'Paused';
    if (ui.resuming && pct < 1) return 'Picking up where you left off';
    if (scanning) return 'Checking Figma for changes';
    if (p?.phase === 'verifying') return 'Verifying your archive';
    if (p?.phase === 'finishing') return 'Finishing up';
    if (p?.phase === 'preparing') return 'Getting ready';
    return 'Archiving your Figma';
  });
  const waiting = $derived(p?.waiting && p.waiting.untilMs > now ? p.waiting : null);
  const src = (path?: string) => (path ? A().fileSrc(path) : '');
</script>

<section class="arch">
  <header>
    <Mark size={56} mode={paused ? 'idle' : 'working'} />
    <div>
      <h1>{title}</h1>
      <p class="muted">
        {#if paused}Nothing is lost — everything saved so far stays safe. Resume whenever you like.
        {:else if p?.phase === 'verifying'}{p.message ?? 'Checking every saved file against its checksum…'}
        {:else}You can leave this running, or close Bigma — it continues next time you open it.{/if}
      </p>
    </div>
    <div class="actions">
      {#if paused}
        <button class="btn primary" onclick={() => startArchive(true)}><Icon name="play" size={15} /> Resume</button>
      {:else}
        <button class="btn" onclick={pause} disabled={!running}><Icon name="pause" size={15} /> Pause</button>
      {/if}
    </div>
  </header>

  {#if ui.error}
    <div class="banner bad" transition:fly={{ y: -6, duration: 200 }}><Icon name="alert" size={16} /> {ui.error}</div>
  {/if}
  {#if waiting && !paused}
    <div class="banner" transition:fly={{ y: -6, duration: 200 }}><Icon name="clock" size={16} /> {waiting.reason} — continuing in {countdown(waiting.untilMs, now)}.</div>
  {/if}

  <div class="meter">
    <Meter {pct} {paused} indeterminate={scanning} />
    <div class="pct">{scanning ? '—' : Math.floor(pct)}<small>{scanning ? '' : '%'}</small></div>
  </div>

  <div class="stats">
    <div><b>{num(p?.filesDone)}<small> / {num(p?.filesTotal)}</small></b><span>files</span></div>
    <div><b>{num(p?.screensDone)}</b><span>screens</span></div>
    <div><b>{num(p?.imagesDone)}</b><span>images</span></div>
    <div><b>{bytes(ui.snap?.archive?.totals.bytes ?? p?.bytesWritten)}</b><span>in archive</span></div>
    <div><b>{paused ? '—' : p?.etaSecs ? duration(p.etaSecs).replace('About ', '') : '…'}</b><span>{p?.etaSecs && !paused ? 'left, roughly' : 'time left'}</span></div>
  </div>

  <div class="row" class:solo={!groups.length}>
    <div class="now card">
      {#if cur && !paused}
        {#key cur.key}
          <div class="thumb" in:scale={{ start: 0.92, duration: 300 }}>
            {#if cur.thumbnailUrl}<img src={cur.thumbnailUrl} alt="" onerror={(e) => ((e.currentTarget as HTMLImageElement).style.visibility = 'hidden')} />{/if}
          </div>
          <div class="what" in:fly={{ x: 10, duration: 300 }}>
            <span class="label">Currently</span>
            <b>{cur.pathLabel}</b>
            <span class="step"><span class="spinner"></span> {cur.step}</span>
          </div>
        {/key}
      {:else}
        <div class="thumb empty"><Icon name={paused ? 'pause' : 'sparkle'} /></div>
        <div class="what">
          <span class="label">{paused ? 'Paused' : 'Currently'}</span>
          <b>{paused ? `${num(p?.filesDone)} of ${num(p?.filesTotal)} files done` : scanning ? 'Reading the list of files from Figma' : (p?.message ?? 'Preparing…')}</b>
        </div>
      {/if}
    </div>
    <FolderSizes {groups} />
  </div>

  <div class="shelf">
    <div class="shelf-head"><span class="label">Safely archived</span>{#if p?.filesUnchanged}<span class="faint">{num(p.filesUnchanged)} already up to date</span>{/if}</div>
    <div class="grid">
      {#each (p?.recent ?? []).slice(0, 12) as r (r.key)}
        <figure animate:flip={{ duration: 300 }} in:fly={{ y: -18, duration: 420 }}>
          <div class="cover">
            {#if r.cover}<img src={src(r.cover)} alt="" onerror={(e) => ((e.currentTarget as HTMLImageElement).style.visibility = 'hidden')} />{/if}
            <span class="badge {r.status}">{#if r.status === 'complete'}<Icon name="check" size={12} />{:else}<Icon name="alert" size={12} />{/if}</span>
          </div>
          <figcaption><b>{r.name}</b><span>{r.unchanged ? 'Unchanged' : `${num(r.screens)} screens`}</span></figcaption>
        </figure>
      {/each}
    </div>
  </div>
</section>

<style>
  .arch {
    height: 100%;
    padding: 24px 56px 22px;
    display: flex;
    flex-direction: column;
    gap: 16px;
    overflow: hidden;
  }
  header {
    display: flex;
    align-items: center;
    gap: 18px;
  }
  header > div:nth-child(2) {
    flex: 1;
  }
  h1 {
    font-size: 30px;
    line-height: 1.1;
  }
  header p {
    margin: 3px 0 0;
    font-size: 13.5px;
  }
  .banner {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 14px;
    border-radius: var(--r);
    background: var(--warn-bg);
    color: var(--ink);
    font-size: 13px;
  }
  .banner :global(svg) {
    color: var(--warn);
    flex: none;
  }
  .banner.bad {
    background: var(--bad-bg);
  }
  .banner.bad :global(svg) {
    color: var(--bad);
  }
  .meter {
    display: flex;
    align-items: flex-end;
    gap: 24px;
  }
  .meter > :global(:first-child) {
    flex: 1;
    min-width: 0;
  }
  .pct {
    width: 118px;
    text-align: right;
    font-size: 56px;
    line-height: 0.9;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    letter-spacing: -0.05em;
    padding-bottom: 8px;
  }
  .pct small {
    font-size: 24px;
    letter-spacing: 0;
    margin-left: 2px;
    color: var(--muted);
  }
  .stats {
    display: grid;
    grid-template-columns: repeat(5, 1fr);
    border-top: 1px solid var(--ink);
    border-bottom: 1px solid var(--line-2);
  }
  .stats div {
    padding: 8px 14px 9px;
    display: flex;
    flex-direction: column-reverse;
    justify-content: flex-end;
    gap: 2px;
  }
  .stats div:first-child {
    padding-left: 0;
  }
  .stats div + div {
    border-left: 1px solid var(--line-2);
  }
  .stats b {
    font-size: 21px;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    letter-spacing: -0.02em;
    white-space: nowrap;
  }
  .stats small {
    font-size: 14px;
    color: var(--faint);
    font-weight: 500;
    letter-spacing: 0;
  }
  .stats span {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--faint);
  }
  .row {
    display: grid;
    grid-template-columns: minmax(0, 0.9fr) minmax(0, 1.1fr);
    gap: 16px;
    align-items: stretch;
  }
  .row.solo {
    grid-template-columns: minmax(0, 1fr);
  }
  .now {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 12px;
    min-height: 120px;
    border-radius: var(--r);
  }
  .thumb {
    width: 128px;
    height: 96px;
    border-radius: 4px;
    overflow: hidden;
    background: var(--surface-2);
    border: 1px solid var(--line);
    flex: none;
    display: grid;
    place-items: center;
    color: var(--faint);
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .what {
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .what b {
    font-size: 15px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .step {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--muted);
    font-size: 13px;
  }
  .step .spinner {
    width: 12px;
    height: 12px;
  }
  .shelf {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .shelf-head {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    font-size: 12.5px;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--line-2);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(6, minmax(0, 1fr));
    gap: 12px;
    overflow: hidden;
  }
  figure {
    margin: 0;
    min-width: 0;
  }
  .cover {
    position: relative;
    aspect-ratio: 4 / 3;
    border-radius: 4px;
    overflow: hidden;
    background: var(--surface);
    border: 1px solid var(--line-2);
  }
  .cover img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    object-position: top;
  }
  .badge {
    position: absolute;
    right: 5px;
    bottom: 5px;
    width: 18px;
    height: 18px;
    border-radius: 4px;
    display: grid;
    place-items: center;
    background: var(--accent);
    color: #fff;
  }
  .badge.partial,
  .badge.failed {
    background: var(--warn);
  }
  figcaption {
    display: flex;
    flex-direction: column;
    margin-top: 6px;
    font-size: 11.5px;
    color: var(--faint);
    min-width: 0;
  }
  figcaption b {
    color: var(--ink);
    font-size: 12.5px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
