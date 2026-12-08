<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../components/Icon.svelte';
  import Sheet from '../components/Sheet.svelte';
  import { A, refresh, toast, ui } from '../lib/store.svelte';
  import type { ImportResult } from '../lib/types';

  const items = $derived(ui.snap?.archive?.native ?? []);
  const saved = $derived(items.filter((i) => i.saved).length);
  let results = $state<ImportResult[]>([]);
  let over = $state(false);
  let unlisten: (() => void) | undefined;

  async function handle(r: ImportResult[]) {
    if (!r.length) return;
    results = r;
    const ok = r.filter((x) => x.ok).length;
    toast(ok ? `Added ${ok} native file${ok === 1 ? '' : 's'} to the archive` : 'No matching files in the archive', ok ? 'ok' : 'warn');
    await refresh();
  }

  onMount(async () => {
    unlisten = await A().onDrop(async (paths) => {
      over = false;
      await handle(await A().importNative(paths));
    });
  });
  onDestroy(() => unlisten?.());
</script>

<Sheet title="Native Figma files" subtitle="Manual backup required — and optional." width={720} onclose={() => (ui.sheet = null)}>
  <div class="explain">
    <p>Figma doesn’t offer any way for apps to download <b>.fig</b>, <b>.jam</b>, <b>.deck</b> and similar files, so Bigma can’t fetch them. Your archive is complete without them — they only matter if you want to <i>re-open</i> a file in Figma someday.</p>
    <ol>
      <li>Open a file in Figma (use the buttons below).</li>
      <li>Choose <b>Main menu → File → Save local copy…</b></li>
      <li>Drop the downloaded files here. Bigma matches each one by name and files it next to its archive.</li>
    </ol>
  </div>

  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div class="drop" class:over ondragenter={() => (over = true)} ondragleave={() => (over = false)}>
    <span class="dico"><Icon name="download" size={18} /></span>
    <div><b>Drop saved Figma files here</b><span>or</span></div>
    <button class="btn small" onclick={async () => handle(await A().pickNativeFiles())}>Choose files…</button>
  </div>

  {#if results.length}
    <ul class="results">
      {#each results as r}<li class:ok={r.ok}><Icon name={r.ok ? 'check' : 'alert'} size={14} /> <span><b>{r.path.split(/[\\/]/).pop()}</b> — {r.message}</span></li>{/each}
    </ul>
  {/if}

  <div class="list-head"><b>{saved} of {items.length} saved</b></div>
  <ul class="list">
    {#each items as it (it.key)}
      <li>
        <span class="ext" class:done={it.saved}>.{it.ext}</span>
        <span class="name">{it.name}</span>
        {#if it.saved}
          <span class="pill ok"><Icon name="check" /> Saved</span>
        {:else if it.url}
          <button class="btn small quiet" onclick={() => A().openFigma(it.url!)}>Open in Figma <Icon name="external" size={13} /></button>
        {/if}
      </li>
    {/each}
  </ul>
</Sheet>

<style>
  .explain p {
    margin: 0 0 10px;
    color: var(--muted);
    font-size: 13.5px;
  }
  .explain b,
  .explain i {
    color: var(--ink);
  }
  .explain ol {
    margin: 0;
    padding-left: 20px;
    font-size: 13.5px;
    display: grid;
    gap: 3px;
  }
  .drop {
    margin: 18px 0 8px;
    padding: 16px;
    border-radius: var(--r);
    border: 1px dashed var(--line-2);
    background: var(--surface-2);
    display: flex;
    align-items: center;
    gap: 14px;
    transition: background 0.12s, border-color 0.12s;
  }
  .drop.over {
    background: var(--accent-soft);
    border: 1px solid var(--accent);
  }
  .dico {
    width: 36px;
    height: 36px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--accent);
    color: #fff;
    flex: none;
  }
  .drop div {
    flex: 1;
    display: flex;
    gap: 8px;
    align-items: baseline;
    color: var(--muted);
    font-size: 13px;
  }
  .drop b {
    color: var(--ink);
    font-size: 14px;
    font-weight: 600;
  }
  .results {
    list-style: none;
    padding: 0;
    margin: 6px 0 0;
    display: grid;
    gap: 4px;
    font-size: 12.5px;
    color: var(--warn);
  }
  .results li {
    display: flex;
    gap: 8px;
    align-items: flex-start;
  }
  .results li.ok {
    color: var(--accent);
  }
  .results span {
    color: var(--muted);
  }
  .results b {
    color: var(--ink);
  }
  .list-head {
    margin: 18px 0 0;
    padding-bottom: 8px;
    border-bottom: 1px solid var(--ink);
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--faint);
  }
  .list-head b {
    font-weight: 600;
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
  }
  .list li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 6px 0;
    border-bottom: 1px solid var(--line);
    font-size: 13.5px;
    min-height: 44px;
  }
  .ext {
    width: 44px;
    font-family: var(--mono);
    font-size: 11px;
    color: var(--faint);
  }
  .ext.done {
    color: var(--accent);
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
