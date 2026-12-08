<script lang="ts">
  import { fly } from 'svelte/transition';
  import Icon from '../components/Icon.svelte';
  import Steps from '../components/Steps.svelte';
  import { A, refresh, toast, ui } from '../lib/store.svelte';
  import type { LinkResult } from '../lib/types';

  let { embedded = false, ondone }: { embedded?: boolean; ondone?: () => void } = $props();

  let text = $state('');
  let busy = $state(false);
  let problems = $state<LinkResult[]>([]);
  let help = $state(false);
  const sources = $derived(ui.snap?.sources ?? []);

  async function add() {
    if (!text.trim() || busy) return;
    busy = true;
    problems = [];
    try {
      const results = await A().addLinks(text);
      problems = results.filter((r) => !r.ok);
      const added = results.filter((r) => r.ok);
      if (added.length > 1) toast(`Added ${added.length} sources. File links will be checked during the next scan.`);
      else if (added.length) toast(`Added ${added[0].name || added[0].kind}`);
      if (!results.length) problems = [{ input: text.trim().slice(0, 60), ok: false, message: 'No Figma links found in what you pasted.' }];
      text = problems.length ? problems.map((p) => p.input).join('\n') : '';
      await refresh();
    } catch (e) {
      toast(String(e), 'bad');
    } finally {
      busy = false;
    }
  }

  function onpaste() {
    setTimeout(add, 30);
  }

  async function remove(id: string) {
    await A().removeSource(id);
    await refresh();
  }

  function next() {
    if (ondone) return ondone();
    ui.view = ui.snap?.hasChosenDestination ? 'results' : 'destination';
    if (ui.view === 'results' && !ui.snap?.scan) ui.view = 'destination';
  }
</script>

<section class="teams" class:embedded>
  {#if !embedded}<div class="top"><Steps current={1} /></div>{/if}
  <div class="body">
    <h1>Which teams should Bigma archive?</h1>
    <p class="lead">Figma doesn’t let apps see which teams you belong to, so paste a link to each team once. Paste several at once — folder links and individual file links work too.</p>

    <div class="paste">
      <textarea
        class="input"
        rows="3"
        placeholder={'https://www.figma.com/files/team/1234…/My-Team\nhttps://www.figma.com/design/AbCd…/A-draft-I-want-to-keep'}
        bind:value={text}
        onpaste={onpaste}
        onkeydown={(e) => e.key === 'Enter' && (e.metaKey || e.ctrlKey) && add()}
        spellcheck="false"
      ></textarea>
      <button class="btn" onclick={add} disabled={!text.trim() || busy}>
        {#if busy}<span class="spinner"></span> Checking…{:else}<Icon name="plus" /> Add{/if}
      </button>
    </div>

    {#each problems as p (p.input)}
      <div class="problem" transition:fly={{ y: -6, duration: 180 }}>
        <Icon name="alert" size={15} />
        <div><b>{p.input.length > 70 ? p.input.slice(0, 70) + '…' : p.input}</b><span>{p.message}</span></div>
      </div>
    {/each}

    {#if sources.length}
      <ul class="sources">
        {#each sources as s (s.id)}
          <li transition:fly={{ y: 8, duration: 220 }}>
            <span class="kind k-{s.kind}"><Icon name={s.kind === 'team' ? 'team' : s.kind === 'folder' ? 'folder' : 'file'} size={16} /></span>
            <div><b>{s.name}</b><span>{s.kind === 'team' ? 'Whole team — every folder and subfolder' : s.kind === 'folder' ? 'Folder and everything inside it' : 'Single file'}</span></div>
            <button class="remove" aria-label="Remove {s.name}" onclick={() => remove(s.id)}><Icon name="x" size={14} /></button>
          </li>
        {/each}
      </ul>
    {/if}

    <div class="notes">
      <button class="disclosure" onclick={() => (help = !help)} aria-expanded={help}>
        <Icon name="chevron" size={14} /> Where do I find a team link?
      </button>
      {#if help}
        <div class="help" transition:fly={{ y: -4, duration: 160 }}>
          <ol>
            <li>In Figma, go to the file browser (from inside a file: <i>Figma menu → Back to files</i>).</li>
            <li>Open the team: click <i>All folders</i> in the sidebar — or on an organization plan, <i>All teams</i>, then the team.</li>
            <li>Copy the address from your browser’s address bar and paste it above. Repeat for each team.</li>
          </ol>
          <p class="faint">In Figma’s desktop app, open the team page in your web browser instead, or use a folder’s <i>Share → Copy link</i>.</p>
        </div>
      {/if}
      <div class="drafts">
        <Icon name="drafts" size={16} />
        <p><b>About drafts:</b> A team link does not include Drafts. Open a draft in Figma, click its <i>Drafts</i> breadcrumb, and paste that folder URL here to include all files in it. Individual file links work too.</p>
      </div>
    </div>
  </div>

  {#if !embedded}
    <footer>
      <button class="btn quiet" onclick={() => (ui.view = 'connect')}><Icon name="back" /> Back</button>
      <button class="btn primary" onclick={next} disabled={!sources.length}>Continue <Icon name="arrow" /></button>
    </footer>
  {/if}
</section>

<style>
  .teams {
    height: 100%;
    display: flex;
    flex-direction: column;
    padding: 20px 56px 24px;
  }
  .teams.embedded {
    padding: 0;
    height: auto;
  }
  .top {
    display: flex;
    justify-content: center;
    margin-bottom: 26px;
  }
  .body {
    flex: 1;
    min-height: 0;
    overflow: auto;
    max-width: 760px;
    width: 100%;
    margin: 0 auto;
  }
  .embedded .body {
    overflow: visible;
  }
  h1 {
    font-size: 36px;
    line-height: 1.05;
  }
  .embedded h1 {
    display: none;
  }
  .lead {
    color: var(--muted);
    font-size: 15px;
    margin: 10px 0 22px;
  }
  .embedded .lead {
    margin-top: 0;
    font-size: 13.5px;
  }
  .paste {
    display: flex;
    gap: 8px;
    align-items: stretch;
  }
  .paste textarea {
    font-family: var(--mono);
    font-size: 12.5px;
  }
  .paste .btn {
    height: auto;
    padding: 0 18px;
  }
  .problem {
    display: flex;
    gap: 10px;
    margin-top: 8px;
    padding: 10px 12px;
    border-radius: var(--r);
    background: var(--warn-bg);
    font-size: 13px;
  }
  .problem :global(svg) {
    color: var(--warn);
    flex: none;
    margin-top: 2px;
  }
  .problem b {
    display: block;
    font-family: var(--mono);
    font-size: 12px;
    font-weight: 500;
    color: var(--muted);
    word-break: break-all;
  }
  .sources {
    list-style: none;
    padding: 0;
    margin: 18px 0 0;
    border-top: 1px solid var(--ink);
  }
  .sources li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 4px;
    border-bottom: 1px solid var(--line-2);
  }
  .sources li > div {
    flex: 1;
    display: flex;
    flex-direction: column;
    font-size: 12.5px;
    color: var(--muted);
    min-width: 0;
  }
  .sources b {
    color: var(--ink);
    font-size: 14px;
    font-weight: 600;
  }
  .kind {
    width: 32px;
    height: 32px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--ink);
    color: #fff;
    flex: none;
  }
  .kind.k-team {
    background: var(--accent);
  }
  .remove {
    width: 28px;
    height: 28px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--faint);
    display: grid;
    place-items: center;
  }
  .remove:hover {
    background: var(--surface-2);
    border-color: var(--line);
    color: var(--ink);
  }
  .notes {
    margin-top: 20px;
    display: grid;
    gap: 12px;
  }
  .disclosure {
    border: 0;
    background: none;
    padding: 0;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--accent);
    font-weight: 600;
    font-size: 13px;
    justify-self: start;
  }
  .disclosure[aria-expanded='true'] :global(svg) {
    transform: rotate(90deg);
  }
  .disclosure :global(svg) {
    transition: transform 0.15s;
  }
  .help {
    padding: 12px 16px;
    border-radius: var(--r);
    background: var(--surface);
    border: 1px solid var(--line);
    font-size: 13px;
  }
  .help ol {
    margin: 0;
    padding-left: 18px;
    display: grid;
    gap: 4px;
  }
  .help p {
    margin: 8px 0 0;
    font-size: 12.5px;
  }
  .drafts {
    display: flex;
    gap: 10px;
    color: var(--muted);
    font-size: 13px;
  }
  .drafts :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--ink);
  }
  .drafts p {
    margin: 0;
  }
  .drafts b {
    color: var(--ink);
    font-weight: 600;
  }
  footer {
    display: flex;
    justify-content: space-between;
    max-width: 760px;
    width: 100%;
    margin: 18px auto 0;
    padding-top: 16px;
    border-top: 1px solid var(--line-2);
  }
</style>
