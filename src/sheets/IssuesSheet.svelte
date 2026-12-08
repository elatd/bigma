<script lang="ts">
  import Icon from '../components/Icon.svelte';
  import Sheet from '../components/Sheet.svelte';
  import { plural } from '../lib/format';
  import { A, refresh, toast, ui } from '../lib/store.svelte';

  const problems = $derived(ui.snap?.archive?.problems ?? []);
  const verification = $derived(ui.snap?.archive?.verification);
  const notes = $derived(ui.snap?.archive?.notes ?? []);

  async function retry() {
    ui.sheet = null;
    try {
      await A().retryFailed();
      ui.error = null;
      ui.paused = false;
      ui.progress = null;
      ui.view = 'archiving';
      await refresh();
    } catch (e) {
      toast(String(e), 'warn');
    }
  }
</script>

<Sheet title="What couldn’t be archived" subtitle="Everything else is safe. Each note says why, and what would fix it." onclose={() => (ui.sheet = null)}>
  {#if !problems.length && verification?.status !== 'problems'}
    <p class="empty"><Icon name="shield" /> Every file was completely archived and verified.</p>
  {/if}
  <ul class="files">
    {#each problems as f (f.key)}
      <li>
        <div class="head">
          <div>
            <b>{f.name}</b>
            <span class="faint">{f.path || 'Drafts & other files'}</span>
          </div>
          <span class="pill {f.status === 'failed' ? 'bad' : 'warn'}">{f.status === 'failed' ? 'Not archived' : 'Partially archived'}</span>
        </div>
        {#each f.issues as i}
          <div class="issue">
            <Icon name={i.severity === 'error' ? 'alert' : 'info'} size={15} />
            <div><b>{i.title}</b><span>{i.detail}</span></div>
          </div>
        {/each}
        {#if f.url}<button class="linkish" onclick={() => A().openFigma(f.url!)}>Open in Figma <Icon name="external" size={12} /></button>{/if}
      </li>
    {/each}
  </ul>
  {#if notes.length}
    <h3>Notes about this account</h3>
    <ul class="notes">
      {#each notes as n}<li><Icon name="info" size={14} /><div><b>{n.title}</b><span>{n.detail}</span></div></li>{/each}
    </ul>
  {/if}
  {#snippet footer()}
    <span class="faint small">Retrying only redoes what’s missing.</span>
    <button class="btn" onclick={() => (ui.sheet = null)}>Close</button>
    {#if problems.length}<button class="btn primary" onclick={retry}><Icon name="refresh" size={15} /> Retry {plural(problems.length, 'file')}</button>{/if}
  {/snippet}
</Sheet>

<style>
  .empty {
    display: flex;
    gap: 10px;
    align-items: center;
    color: var(--accent);
    font-weight: 600;
  }
  .files {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 10px;
  }
  .files li {
    padding: 14px 16px;
    border-radius: var(--r);
    background: var(--surface-2);
    border: 1px solid var(--line);
    display: grid;
    gap: 10px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    gap: 12px;
    align-items: flex-start;
    padding-bottom: 10px;
    border-bottom: 1px solid var(--line);
  }
  .head div {
    display: flex;
    flex-direction: column;
    font-size: 12.5px;
  }
  .head b {
    font-size: 15px;
    font-weight: 600;
  }
  .issue {
    display: flex;
    gap: 10px;
    font-size: 13px;
    color: var(--muted);
  }
  .issue :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--warn);
  }
  .issue div {
    display: flex;
    flex-direction: column;
  }
  .issue b {
    color: var(--ink);
    font-weight: 600;
  }
  .linkish {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font-weight: 600;
    font-size: 12.5px;
    justify-self: start;
    display: inline-flex;
    align-items: center;
    gap: 4px;
  }
  h3 {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    margin: 22px 0 10px;
    color: var(--faint);
  }
  .notes {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 10px;
    font-size: 12.5px;
    color: var(--muted);
  }
  .notes li {
    display: flex;
    gap: 10px;
  }
  .notes :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .notes div {
    display: flex;
    flex-direction: column;
  }
  .notes b {
    color: var(--ink);
    font-weight: 600;
  }
  .small {
    font-size: 12px;
    margin-right: auto;
  }
</style>
