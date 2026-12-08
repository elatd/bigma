<script lang="ts">
  import { fly } from 'svelte/transition';
  import Icon from '../components/Icon.svelte';
  import FolderSizes from '../components/FolderSizes.svelte';
  import { duration, num, plural } from '../lib/format';
  import { startArchive, startScan, ui } from '../lib/store.svelte';

  const scan = $derived(ui.snap?.scan);
  const excluded = $derived(new Set(ui.snap?.excluded ?? []));
  const selected = $derived(scan ? scan.files - scan.groups.reduce((n, g) => n + g.files.filter((f) => excluded.has(f.key)).length, 0) : 0);
  const isUpdate = $derived(!!ui.snap?.archive);
  const teams = $derived.by(() => {
    const m = new Map<string, { files: number; folders: number; thumbs: string[] }>();
    for (const g of scan?.groups ?? []) {
      const t = m.get(g.subtitle) ?? { files: 0, folders: 0, thumbs: [] };
      t.files += g.files.length;
      t.folders += 1;
      for (const f of g.files) if (f.thumbnailUrl && t.thumbs.length < 5) t.thumbs.push(f.thumbnailUrl);
      m.set(g.subtitle, t);
    }
    return [...m.entries()];
  });
  let showProblems = $state(false);
</script>

<section class="results">
  {#if !scan}
    <div class="empty">
      <h1>Nothing scanned yet</h1>
      <button class="btn primary large" onclick={startScan}>Look through Figma</button>
    </div>
  {:else}
    <div class="main">
      <div class="headline" in:fly={{ y: 12, duration: 400 }}>
        <div class="big">{num(scan.files)}</div>
        <div>
          <h1>{scan.files === 1 ? 'file' : 'files'} found</h1>
          <p class="muted">in {plural(scan.folders, 'folder')} across {plural(scan.teams, 'team')}{scan.branches ? ` · ${plural(scan.branches, 'branch', 'branches')}` : ''}</p>
        </div>
      </div>

      {#if isUpdate}
        <div class="delta" in:fly={{ y: 12, duration: 400, delay: 80 }}>
          <span class="pill" class:warn={scan.newFiles > 0}>{plural(scan.newFiles, 'new file')}</span>
          <span class="pill" class:warn={scan.changedFiles > 0}>{num(scan.changedFiles)} changed or incomplete</span>
          <span class="pill ok">{num(scan.unchangedFiles)} already safe</span>
        </div>
      {/if}

      <ul class="teams" in:fly={{ y: 12, duration: 400, delay: 120 }}>
        {#each teams as [name, t]}
          <li>
            <div class="strip">{#each t.thumbs as src}<img {src} alt="" onerror={(e) => ((e.currentTarget as HTMLImageElement).style.visibility = 'hidden')} />{/each}</div>
            <div class="tname"><b>{name}</b><span>{plural(t.files, 'file')} · {plural(t.folders, 'folder')}</span></div>
          </li>
        {/each}
      </ul>
      <FolderSizes groups={scan.groups} />
    </div>

    <aside in:fly={{ y: 16, duration: 450, delay: 160 }}>
      <div class="eta card">
        <span class="ico"><Icon name="clock" size={17} /></span>
        <div>
          <b>{duration(scan.estimateMinutes * 60)}</b>
          <span>Figma lets apps download about ten files a minute. Leave Bigma running — or close it; it carries on next time you open it.</span>
        </div>
      </div>

      {#if scan.problems.length}
        <div class="card problems">
          <button class="disclosure" onclick={() => (showProblems = !showProblems)}>
            <Icon name="info" size={16} /> {plural(scan.problems.length, 'thing')} to know <Icon name="chevron" size={14} />
          </button>
          {#if showProblems}
            <ul>
              {#each scan.problems as pr}<li><b>{pr.source}: {pr.title}</b><span>{pr.detail}</span></li>{/each}
            </ul>
          {/if}
        </div>
      {/if}

      <div class="cta">
        <button class="btn primary large" onclick={() => startArchive(false)} disabled={!selected}>
          {isUpdate ? 'Update Archive' : 'Archive Everything'} <span class="disc"><Icon name="arrow" /></span>
        </button>
        {#if selected !== scan.files}<p class="faint note">{num(selected)} of {num(scan.files)} files selected</p>{/if}
        <div class="secondary">
          <button class="btn small" onclick={() => (ui.sheet = 'select')}>Choose files…</button>
          <button class="btn small" onclick={() => (ui.sheet = 'settings')}><Icon name="gear" size={15} /> Options</button>
        </div>
        <p class="dest faint">Saving to <b>{ui.snap?.prettyDestination}</b></p>
      </div>
    </aside>
  {/if}
</section>

<style>
  .results {
    height: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1.25fr) minmax(300px, 0.85fr);
    gap: 48px;
    padding: 36px 56px;
    align-items: center;
  }
  .main { min-height: 0; max-height: 100%; overflow-y: auto; }
  .empty {
    grid-column: 1 / -1;
    text-align: center;
    display: grid;
    gap: 20px;
    justify-items: center;
  }
  .headline {
    display: flex;
    align-items: flex-end;
    gap: 18px;
    padding-bottom: 18px;
    border-bottom: 1px solid var(--ink);
  }
  .big {
    font-size: 112px;
    line-height: 0.82;
    font-weight: 500;
    letter-spacing: -0.06em;
    color: var(--ink);
    font-variant-numeric: tabular-nums;
  }
  h1 {
    font-size: 32px;
  }
  .headline p {
    margin: 4px 0 0;
  }
  .delta {
    display: flex;
    gap: 6px;
    margin-top: 16px;
    flex-wrap: wrap;
  }
  .teams {
    list-style: none;
    padding: 0;
    margin: 22px 0 22px;
    display: grid;
    gap: 8px;
  }
  .teams li {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 10px 14px 10px 10px;
    border-radius: var(--r);
    background: var(--surface);
    border: 1px solid var(--line);
  }
  .strip {
    display: flex;
    flex: none;
    min-width: 58px;
  }
  .strip img:last-child {
    margin-right: 0;
  }
  .strip img {
    width: 58px;
    height: 44px;
    object-fit: cover;
    border-radius: 4px;
    border: 1px solid var(--line-2);
    outline: 2px solid var(--surface);
    margin-right: -24px;
    background: var(--surface-2);
  }
  .tname {
    display: flex;
    flex-direction: column;
    font-size: 12.5px;
    color: var(--muted);
  }
  .tname b {
    color: var(--ink);
    font-size: 15px;
    font-weight: 600;
  }
  aside {
    display: grid;
    gap: 12px;
  }
  .eta {
    display: flex;
    gap: 14px;
    padding: 16px;
  }
  .ico {
    width: 32px;
    height: 32px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--ink);
    color: #fff;
    flex: none;
  }
  .eta div {
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .eta b {
    color: var(--ink);
    font-size: 17px;
    font-weight: 600;
    letter-spacing: -0.01em;
  }
  .eta span {
    color: var(--muted);
    font-size: 13px;
  }
  .problems {
    padding: 12px 16px;
  }
  .problems ul {
    margin: 10px 0 2px;
    padding: 10px 0 0;
    border-top: 1px solid var(--line);
    list-style: none;
    display: grid;
    gap: 8px;
    font-size: 12.5px;
  }
  .problems li {
    display: flex;
    flex-direction: column;
    color: var(--muted);
  }
  .problems li b {
    color: var(--ink);
    font-weight: 600;
  }
  .disclosure {
    border: 0;
    background: none;
    padding: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--ink);
    font-weight: 600;
    font-size: 13.5px;
    width: 100%;
  }
  .disclosure :global(svg:first-child) {
    color: var(--accent);
  }
  .disclosure :global(svg:last-child) {
    margin-left: auto;
    color: var(--faint);
  }
  .cta {
    margin-top: 6px;
    display: grid;
    justify-items: stretch;
    gap: 10px;
  }
  .cta .large {
    justify-content: space-between;
  }
  .note {
    text-align: center;
    margin: 0;
    font-size: 12.5px;
  }
  .secondary {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 8px;
  }
  .dest {
    text-align: center;
    margin: 2px 0 0;
    font-size: 12.5px;
  }
  .dest b {
    color: var(--muted);
    font-weight: 600;
  }
</style>
