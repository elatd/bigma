<script lang="ts">
  import Sheet from '../components/Sheet.svelte';
  import { num } from '../lib/format';
  import { A, refresh, ui } from '../lib/store.svelte';

  const groups = $derived(ui.snap?.scan?.groups ?? []);
  let excluded = $state(new Set<string>(ui.snap?.excluded ?? []));
  const total = $derived(groups.reduce((n, g) => n + g.files.length, 0));
  const chosen = $derived(total - groups.reduce((n, g) => n + g.files.filter((f) => excluded.has(f.key)).length, 0));

  function toggle(key: string) {
    const next = new Set(excluded);
    next.has(key) ? next.delete(key) : next.add(key);
    excluded = next;
  }
  function toggleGroup(keys: string[], on: boolean) {
    const next = new Set(excluded);
    keys.forEach((k) => (on ? next.delete(k) : next.add(k)));
    excluded = next;
  }
  async function save() {
    await A().setOptions({ excluded: [...excluded] });
    await refresh();
    ui.sheet = null;
  }
</script>

<Sheet title="Choose files" subtitle="Everything is selected by default. Unselected files are skipped — they aren’t deleted from an existing archive." width={720} onclose={() => (ui.sheet = null)}>
  <div class="bulk">
    <button class="btn small quiet" onclick={() => (excluded = new Set())}>Select all</button>
    <button class="btn small quiet" onclick={() => (excluded = new Set(groups.flatMap((g) => g.files.map((f) => f.key))))}>Select none</button>
  </div>
  {#each groups as g (g.id)}
    {@const keys = g.files.map((f) => f.key)}
    {@const on = keys.filter((k) => !excluded.has(k)).length}
    <div class="group">
      <label class="ghead">
        <input type="checkbox" checked={on === keys.length} indeterminate={on > 0 && on < keys.length} onchange={(e) => toggleGroup(keys, (e.currentTarget as HTMLInputElement).checked)} />
        <b>{g.title}</b><span class="faint">{g.subtitle} · {num(on)}/{num(keys.length)}</span>
      </label>
      <div class="files">
        {#each g.files as f (f.key)}
          <label class="file">
            <input type="checkbox" checked={!excluded.has(f.key)} onchange={() => toggle(f.key)} />
            {#if f.thumbnailUrl}<img src={f.thumbnailUrl} alt="" />{:else}<span class="ph"></span>{/if}
            <span class="n">{f.name}</span>
            {#if f.state !== 'unchanged'}<span class="state {f.state}">{f.state}</span>{/if}
          </label>
        {/each}
      </div>
    </div>
  {/each}
  {#snippet footer()}
    <span class="faint count">{num(chosen)} of {num(total)} files</span>
    <button class="btn" onclick={() => (ui.sheet = null)}>Cancel</button>
    <button class="btn primary" onclick={save}>Done</button>
  {/snippet}
</Sheet>

<style>
  .bulk {
    display: flex;
    gap: 6px;
    margin: 0 0 12px;
  }
  .group {
    padding: 12px 0;
    border-top: 1px solid var(--line);
  }
  .group:first-of-type {
    border-top-color: var(--ink);
  }
  .ghead {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 14px;
  }
  .ghead b {
    font-weight: 600;
  }
  .ghead span {
    font-size: 12.5px;
  }
  .files {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 4px 16px;
    margin: 8px 0 0 26px;
  }
  .file {
    display: flex;
    align-items: center;
    gap: 10px;
    font-size: 13px;
    padding: 4px 0;
    min-width: 0;
  }
  .file img,
  .ph {
    width: 38px;
    height: 28px;
    border-radius: 3px;
    object-fit: cover;
    background: var(--surface-2);
    border: 1px solid var(--line);
    flex: none;
  }
  .n {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .state {
    font-size: 10px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.07em;
    color: var(--accent);
  }
  input[type='checkbox'] {
    accent-color: var(--accent);
    width: 15px;
    height: 15px;
    flex: none;
  }
  .count {
    margin-right: auto;
    font-size: 12.5px;
  }
</style>
