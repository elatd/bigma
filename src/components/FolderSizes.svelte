<script lang="ts">
  import type { TreeGroup } from '../lib/types';
  import { bytes, num } from '../lib/format';

  let { groups }: { groups: TreeGroup[] } = $props();
  const complete = $derived(groups.every((g) => g.completeFiles === g.files.length));
</script>

{#if groups.length}
  <section class="folders" aria-label="Folder sizes">
    <div class="heading"><span class="label">Folder sizes</span><span class="label">{complete ? 'Saved size' : 'Saved so far'}</span></div>
    <p class="hint">{complete ? 'Saved file data directly in each folder.' : 'Saved file data directly in each folder. Figma does not provide the final size before download.'}</p>
    <ul class="scroll-y">
      {#each groups as group (group.id)}
        {@const pct = group.files.length ? (group.completeFiles / group.files.length) * 100 : 0}
        <li>
          <div class="folder"><b title={`${group.subtitle} / ${group.title}`}>{group.title}</b><span>{group.subtitle} · {num(group.completeFiles)} / {num(group.files.length)} files complete</span></div>
          <span class="gauge" aria-hidden="true"><i style="width:{pct}%"></i></span>
          <strong>{group.archivedBytes ? bytes(group.archivedBytes) : group.completeFiles === group.files.length ? '0 bytes' : '—'}</strong>
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  .folders { min-height: 0; }
  .heading { display: flex; justify-content: space-between; gap: 16px; }
  .hint { color: var(--muted); font-size: 12px; margin: 4px 0 8px; }
  ul { list-style: none; padding: 0; margin: 0; max-height: 150px; overflow-y: auto; border: 1px solid var(--line); border-radius: var(--r); background: var(--surface); }
  li { display: flex; align-items: center; justify-content: space-between; gap: 14px; padding: 8px 12px; border-bottom: 1px solid var(--line); }
  li:last-child { border-bottom: 0; }
  .folder { flex: 1; display: flex; flex-direction: column; gap: 1px; min-width: 0; }
  .folder b { font-size: 13px; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .folder span { color: var(--muted); font-size: 11px; }
  .gauge { width: 64px; height: 4px; background: var(--well); flex: none; }
  .gauge i { display: block; height: 100%; background: var(--accent); }
  strong { width: 72px; text-align: right; font-size: 13px; font-weight: 600; font-variant-numeric: tabular-nums; white-space: nowrap; }
</style>
