<script lang="ts">
  import { fly } from 'svelte/transition';
  import Icon from '../components/Icon.svelte';
  import FolderSizes from '../components/FolderSizes.svelte';
  import Mark from '../components/Mark.svelte';
  import { ago, bytes, date, num, plural } from '../lib/format';
  import { A, startArchive, toast, ui } from '../lib/store.svelte';

  const a = $derived(ui.snap?.archive);
  const t = $derived(a?.totals);
  const verified = $derived(a?.verification?.status === 'verified');
  const problems = $derived(a?.problems ?? []);
  const nativeSaved = $derived(a?.native.filter((n) => n.saved).length ?? 0);
  const nativeTotal = $derived(a?.native.length ?? 0);
  const allSafe = $derived(verified && (t?.partial ?? 0) === 0 && (t?.failed ?? 0) === 0);

  const title = $derived.by(() => {
    if (!t) return 'Your archive';
    if (a?.verification?.status === 'problems') return 'Your archive needs a look';
    if (allSafe) return 'Your work is safe now.';
    if ((t.failed ?? 0) === 0) return 'Your work is safe — with a few notes.';
    return 'Most of your work is safe.';
  });

  async function open() {
    try {
      await A().openArchive();
    } catch (e) {
      toast(String(e), 'bad');
    }
  }
</script>

{#if a && t}
  <section class="done">
    <div class="left">
      <div class="hero" in:fly={{ y: 14, duration: 500 }}>
        <Mark size={92} mode={verified && (t.failed ?? 0) === 0 ? 'safe' : 'warn'} />
        <div>
          <h1>{title}</h1>
          <p class="muted">
            {#if verified}<span class="ok-inline"><Icon name="shield" size={14} /> Verified {date(a.verification?.at)}</span> ·{/if}
            {plural(t.files, 'file')} · {bytes(t.bytes)} in <button class="pathlink" onclick={() => A().revealArchive()}>{a.prettyRoot}</button>
          </p>
        </div>
      </div>

      <div class="tiles" in:fly={{ y: 14, duration: 500, delay: 80 }}>
        <div class="tile good"><b>{num(t.complete)}</b><span>completely archived</span></div>
        <div class="tile" class:warn={t.partial > 0}><b>{num(t.partial)}</b><span>partially archived</span></div>
        <div class="tile" class:bad={t.failed > 0}><b>{num(t.failed)}</b><span>not archived</span></div>
      </div>

      <p class="inventory" in:fly={{ y: 14, duration: 500, delay: 120 }}>
        {plural(t.screens, 'screen')} · {plural(t.images, 'original image')} · {plural(t.comments, 'comment')} · {plural(t.versions, 'version')} of history{t.branches ? ` · ${plural(t.branches, 'branch', 'branches')}` : ''}
      </p>

      <FolderSizes groups={ui.snap?.scan?.groups ?? []} />

      <div class="actions" in:fly={{ y: 14, duration: 500, delay: 160 }}>
        <button class="btn primary large" onclick={open}><span class="disc start"><Icon name="photos" /></span> Open Archive</button>
        <button class="btn large" onclick={() => A().revealArchive()}><Icon name="folder" /> Show in {navigator.platform.startsWith('Win') ? 'Explorer' : 'Finder'}</button>
        <button class="btn large quiet" onclick={() => startArchive(true)}><Icon name="refresh" /> Update Archive</button>
      </div>

      {#if problems.length}
        <div class="attention card" in:fly={{ y: 14, duration: 500, delay: 200 }}>
          <Icon name="alert" size={18} />
          <div>
            <b>{plural(problems.length, 'file needs', 'files need')} attention</b>
            <span>{problems[0].issues[0]?.title ?? 'Some parts couldn’t be saved'}{problems.length > 1 ? ', and more' : ''}.</span>
          </div>
          <button class="btn small" onclick={() => (ui.sheet = 'issues')}>Review {plural(problems.length, 'issue')}</button>
        </div>
      {/if}

      <p class="updated faint">Last updated {ago(a.lastSuccessfulArchiveAt)}. Choose <i>Update Archive</i> any time — only new and changed files are downloaded.</p>
    </div>

    <aside class="card checklist" in:fly={{ y: 18, duration: 550, delay: 120 }}>
      <h2>Before you cancel Figma</h2>
      <ul>
        <li class:ok={t.partial + t.failed === 0} class:warn={t.partial + t.failed > 0}>
          <span class="mark">{#if t.partial + t.failed === 0}<Icon name="check" size={13} />{:else}<Icon name="alert" size={13} />{/if}</span>
          <div>
            <b>{t.partial + t.failed === 0 ? 'Every file Bigma found is archived' : `${plural(t.partial + t.failed, 'file')} not fully archived`}</b>
            {#if t.partial + t.failed > 0}<button class="linkish" onclick={() => (ui.sheet = 'issues')}>See what’s missing and why</button>{/if}
          </div>
        </li>
        <li class:ok={verified} class:warn={!verified}>
          <span class="mark">{#if verified}<Icon name="check" size={13} />{:else}<Icon name="alert" size={13} />{/if}</span>
          <div><b>{verified ? 'Archive verified' : 'Verification found problems'}</b><span>{verified ? `Every file checked against its checksum on ${date(a.verification?.at)}.` : 'Choose Retry to repair them.'}</span></div>
        </li>
        <li class="neutral">
          <span class="mark"><Icon name="drafts" size={13} /></span>
          <div><b>Check Drafts and other teams</b><span>Team links don't include Drafts. <button class="linkish" onclick={() => (ui.sheet = 'settings')}>Add a Drafts folder link</button> or individual file links, then update the archive.</span></div>
        </li>
        <li class="neutral">
          <span class="mark"><Icon name="box" size={13} /></span>
          <div><b>Native .fig files <span class="opt">optional</span></b><span>{nativeSaved} of {nativeTotal} saved by hand — only needed to re-open files in Figma later. <button class="linkish" onclick={() => (ui.sheet = 'native')}>How to add them</button></span></div>
        </li>
        <li class="ok">
          <span class="mark"><Icon name="check" size={13} /></span>
          <div><b>Opens without Figma or Bigma</b><span><button class="linkish" onclick={open}>Try it now</button> — it’s a web page in the archive folder.</span></div>
        </li>
      </ul>
      <p class="tip"><Icon name="info" size={14} /> Check that Drafts and other teams are included, then keep a second copy on an external drive, Time Machine or cloud backup before your plan downgrades. Afterwards Figma limits downloads to a few per month.</p>
    </aside>
  </section>
{/if}

<style>
  .done {
    height: 100%;
    display: grid;
    grid-template-columns: minmax(0, 1.25fr) minmax(310px, 0.8fr);
    gap: 40px;
    padding: 30px 48px 30px 56px;
    align-items: center;
  }
  .left { max-height: 100%; overflow-y: auto; }
  .hero {
    display: flex;
    align-items: center;
    gap: 22px;
  }
  h1 {
    font-size: 38px;
    line-height: 1.05;
  }
  .hero p {
    margin: 8px 0 0;
    font-size: 13.5px;
  }
  .ok-inline {
    color: var(--accent);
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-weight: 600;
  }
  .ok-inline :global(svg) {
    vertical-align: -2px;
  }
  .pathlink {
    border: 0;
    background: none;
    padding: 0;
    color: var(--ink);
    font-weight: 600;
    text-decoration: underline;
    text-decoration-color: var(--line-2);
    text-decoration-thickness: 1px;
    text-underline-offset: 3px;
  }
  .pathlink:hover {
    text-decoration-color: var(--ink);
  }
  .tiles {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    margin-top: 26px;
    border-top: 1px solid var(--ink);
    border-bottom: 1px solid var(--line-2);
  }
  .tile {
    padding: 10px 16px 12px;
    display: flex;
    flex-direction: column;
  }
  .tile:first-child {
    padding-left: 0;
  }
  .tile + .tile {
    border-left: 1px solid var(--line-2);
  }
  .tile b {
    font-size: 40px;
    line-height: 1.1;
    font-weight: 500;
    font-variant-numeric: tabular-nums;
    letter-spacing: -0.045em;
  }
  .tile span {
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--faint);
  }
  .tile.good b {
    color: var(--accent);
  }
  .tile.warn b {
    color: var(--warn);
  }
  .tile.bad b {
    color: var(--bad);
  }
  .inventory {
    color: var(--muted);
    font-size: 13px;
    margin: 12px 0 18px;
  }
  .actions {
    display: flex;
    gap: 8px;
    margin-top: 24px;
    flex-wrap: wrap;
  }
  .attention {
    margin-top: 16px;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 14px;
    border-radius: var(--r);
    background: var(--warn-bg);
    border-color: transparent;
    color: var(--warn);
  }
  .attention div {
    flex: 1;
    display: flex;
    flex-direction: column;
    font-size: 13px;
    color: var(--muted);
  }
  .attention b {
    color: var(--ink);
    font-size: 14px;
    font-weight: 600;
  }
  .updated {
    margin-top: 16px;
    font-size: 12.5px;
  }
  .checklist {
    padding: 20px 20px 18px;
  }
  .checklist h2 {
    font-size: 19px;
    padding-bottom: 12px;
    margin-bottom: 14px;
    border-bottom: 1px solid var(--ink);
  }
  .checklist ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 14px;
  }
  .checklist li {
    display: flex;
    gap: 12px;
  }
  .checklist li > div {
    display: flex;
    flex-direction: column;
    gap: 1px;
    font-size: 12.5px;
    color: var(--muted);
  }
  .checklist b {
    color: var(--ink);
    font-size: 13.5px;
    font-weight: 600;
  }
  .mark {
    width: 22px;
    height: 22px;
    border-radius: 5px;
    display: grid;
    place-items: center;
    flex: none;
    background: var(--surface-2);
    border: 1px solid var(--line-2);
    color: var(--ink);
  }
  li.ok .mark {
    background: var(--accent);
    border-color: var(--accent);
    color: #fff;
  }
  li.warn .mark {
    background: var(--warn-bg);
    border-color: transparent;
    color: var(--warn);
  }
  .opt {
    font-size: 10px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.08em;
    color: var(--faint);
    margin-left: 4px;
    padding: 1px 5px;
    border: 1px solid var(--line-2);
    border-radius: 4px;
    vertical-align: 1px;
  }
  .linkish {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font-weight: 600;
    font-size: inherit;
    text-align: left;
  }
  .linkish:hover {
    text-decoration: underline;
    text-underline-offset: 2px;
  }
  .tip {
    display: flex;
    gap: 8px;
    margin: 18px 0 0;
    padding-top: 14px;
    border-top: 1px solid var(--line);
    font-size: 12px;
    color: var(--muted);
  }
  .tip :global(svg) {
    flex: none;
    margin-top: 2px;
  }
</style>
