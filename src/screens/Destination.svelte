<script lang="ts">
  import Icon from '../components/Icon.svelte';
  import Steps from '../components/Steps.svelte';
  import { A, refresh, startScan, toast, ui } from '../lib/store.svelte';

  let busy = $state(false);
  const path = $derived(ui.snap?.prettyDestination ?? '~/Documents/Figma Archive');
  const existing = $derived(!!ui.snap?.archive);

  async function choose() {
    const picked = await A().chooseDestination();
    if (!picked) return;
    try {
      ui.snap = await A().setDestination(picked);
    } catch (e) {
      toast(String(e), 'bad');
    }
  }

  async function go() {
    busy = true;
    try {
      ui.snap = await A().setDestination(ui.snap?.destination ?? '~/Documents/Figma Archive');
      await refresh();
      await startScan();
    } catch (e) {
      toast(String(e), 'bad');
    } finally {
      busy = false;
    }
  }
</script>

<section class="dest">
  <div class="top"><Steps current={2} /></div>
  <div class="body">
    <div class="art" aria-hidden="true">
      <div class="drawer"><span></span><span></span><span></span></div>
      <div class="lip"></div>
    </div>
    <h1>Where should we save your archive?</h1>
    <p class="lead">One folder holds everything: the complete design data, a picture of every screen, original images, comments and version history — plus a page that lets you browse it all without Figma.</p>

    <div class="folder card">
      <span class="ico"><Icon name="folder" size={20} /></span>
      <div class="where">
        <b class="selectable">{path}</b>
        <span>{existing ? 'An existing Bigma archive — it will be updated, not duplicated.' : 'Created if it doesn’t exist yet.'}</span>
      </div>
      <button class="btn small" onclick={choose}>Change…</button>
    </div>

    <button class="btn primary large" onclick={go} disabled={busy}>
      {#if busy}<span class="spinner"></span>{/if} Save here and look through Figma <span class="disc"><Icon name="arrow" /></span>
    </button>
    <p class="faint tip">Tip: a folder that’s already backed up (Time Machine, iCloud Drive, an external drive) gives you a second copy for free.</p>
  </div>
  <footer>
    <button class="btn quiet" onclick={() => (ui.view = 'teams')}><Icon name="back" /> Back</button>
  </footer>
</section>

<style>
  .dest {
    height: 100%;
    display: flex;
    flex-direction: column;
    padding: 20px 56px 24px;
  }
  .top {
    display: flex;
    justify-content: center;
  }
  .body {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
    max-width: 640px;
    margin: 0 auto;
  }
  h1 {
    font-size: 38px;
    line-height: 1.05;
  }
  .lead {
    color: var(--muted);
    font-size: 15px;
    margin: 12px 0 28px;
  }
  .folder {
    display: flex;
    align-items: center;
    gap: 14px;
    width: 100%;
    padding: 14px 14px 14px 16px;
    text-align: left;
    margin-bottom: 24px;
    border-radius: var(--r);
  }
  .ico {
    width: 40px;
    height: 40px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--ink);
    color: #fff;
    flex: none;
  }
  .where {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .where b {
    font-size: 15px;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .where span {
    color: var(--muted);
    font-size: 12.5px;
  }
  .tip {
    font-size: 12.5px;
    margin: 16px 0 0;
  }
  footer {
    display: flex;
    padding-top: 16px;
    border-top: 1px solid var(--line-2);
  }
  /* A flat drawer of files, the middle one ours. */
  .art {
    width: 132px;
    height: 96px;
    margin-bottom: 28px;
    position: relative;
  }
  .drawer {
    position: absolute;
    inset: 0 0 18px;
    display: flex;
    align-items: flex-end;
    justify-content: center;
    gap: 7px;
  }
  .drawer span {
    width: 28px;
    height: 56px;
    border-radius: 4px;
    background: var(--surface-2);
    border: 1px solid var(--line-2);
    animation: file 3.2s var(--ease) infinite;
  }
  .drawer span:nth-child(2) {
    height: 68px;
    animation-delay: 0.22s;
    background: var(--accent);
    border-color: var(--accent);
  }
  .drawer span:nth-child(3) {
    height: 48px;
    animation-delay: 0.44s;
  }
  .lip {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 40px;
    border-radius: 8px;
    background: var(--ink);
  }
  .lip::after {
    content: '';
    position: absolute;
    left: 50%;
    top: 14px;
    width: 32px;
    height: 4px;
    margin-left: -16px;
    border-radius: 2px;
    background: rgba(255, 255, 255, 0.35);
  }
  @keyframes file {
    0%,
    100% {
      transform: translateY(0);
    }
    40% {
      transform: translateY(-8px);
    }
  }
</style>
