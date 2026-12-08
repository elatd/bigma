<script lang="ts">
  import { onMount } from 'svelte';
  import { fade, fly } from 'svelte/transition';
  import Icon from './components/Icon.svelte';
  import Archiving from './screens/Archiving.svelte';
  import Connect from './screens/Connect.svelte';
  import Destination from './screens/Destination.svelte';
  import Done from './screens/Done.svelte';
  import Results from './screens/Results.svelte';
  import Scan from './screens/Scan.svelte';
  import Teams from './screens/Teams.svelte';
  import Welcome from './screens/Welcome.svelte';
  import IssuesSheet from './sheets/IssuesSheet.svelte';
  import NativeSheet from './sheets/NativeSheet.svelte';
  import SelectSheet from './sheets/SelectSheet.svelte';
  import SettingsSheet from './sheets/SettingsSheet.svelte';
  import { init, ui } from './lib/store.svelte';

  let fatal = $state('');
  onMount(() => {
    init().catch((e) => (fatal = String(e)));
  });
  const showGear = $derived(!!ui.snap?.connected && !['welcome', 'connect', 'loading'].includes(ui.view));
</script>

<div class="app">
  <div class="titlebar" data-tauri-drag-region>
    <div class="brand" data-tauri-drag-region>
      <span class="glyph" aria-hidden="true"><i></i></span>
      <span data-tauri-drag-region>Bigma</span>
    </div>
    <div class="right">
      {#if showGear}
        <button class="gear" aria-label="Options" onclick={() => (ui.sheet = 'settings')}><Icon name="gear" size={17} /></button>
      {/if}
    </div>
  </div>

  <main>
    {#if fatal}
      <div class="fatal"><Icon name="alert" /> {fatal}</div>
    {:else}
      {#key ui.view}
        <div class="view" in:fly={{ y: 8, duration: 260, delay: 70 }} out:fade={{ duration: 70 }}>
          {#if ui.view === 'welcome'}<Welcome />
          {:else if ui.view === 'connect'}<Connect />
          {:else if ui.view === 'teams'}<Teams />
          {:else if ui.view === 'destination'}<Destination />
          {:else if ui.view === 'scan'}<Scan />
          {:else if ui.view === 'results'}<Results />
          {:else if ui.view === 'archiving'}<Archiving />
          {:else if ui.view === 'done'}<Done />
          {:else}<div class="loading"><span class="spinner"></span></div>{/if}
        </div>
      {/key}
    {/if}
  </main>

  {#if ui.sheet === 'issues'}<IssuesSheet />{/if}
  {#if ui.sheet === 'native'}<NativeSheet />{/if}
  {#if ui.sheet === 'settings'}<SettingsSheet />{/if}
  {#if ui.sheet === 'select'}<SelectSheet />{/if}

  {#if ui.toast}
    <div class="toast {ui.toast.tone}" role="status" transition:fly={{ y: 12, duration: 200 }}>
      <Icon name={ui.toast.tone === 'ok' ? 'check' : 'alert'} size={16} />
      {ui.toast.text}
    </div>
  {/if}
</div>

<style>
  .app {
    position: relative;
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--bg);
  }
  .titlebar {
    position: relative;
    z-index: 2;
    height: 44px;
    flex: none;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 0 16px 0 84px;
    border-bottom: 1px solid var(--line);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
    font-size: 13px;
    color: var(--ink);
    letter-spacing: -0.01em;
  }
  .glyph {
    width: 16px;
    height: 16px;
    border-radius: 4px;
    background: var(--accent);
    display: grid;
    place-items: center;
  }
  .glyph i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #fff;
  }
  .right {
    position: absolute;
    right: 12px;
    top: 0;
    height: 100%;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .gear {
    width: 30px;
    height: 30px;
    border-radius: 6px;
    border: 1px solid transparent;
    background: transparent;
    color: var(--muted);
    display: grid;
    place-items: center;
  }
  .gear:hover {
    background: var(--surface-2);
    border-color: var(--line);
    color: var(--ink);
  }
  main {
    position: relative;
    z-index: 1;
    flex: 1;
    min-height: 0;
  }
  .view {
    position: absolute;
    inset: 0;
  }
  .loading {
    height: 100%;
    display: grid;
    place-items: center;
  }
  .fatal {
    margin: 60px auto;
    max-width: 560px;
    display: flex;
    gap: 10px;
    color: var(--bad);
  }
  .toast {
    position: fixed;
    z-index: 60;
    left: 50%;
    bottom: 24px;
    transform: translateX(-50%);
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 14px;
    border-radius: var(--r);
    background: var(--ink);
    color: #fff;
    font-size: 13px;
    font-weight: 500;
    box-shadow: 0 12px 30px -12px rgba(0, 0, 0, 0.45);
    max-width: min(620px, calc(100vw - 48px));
  }
  .toast.ok :global(svg) {
    color: #8ea8ff;
  }
  .toast.warn :global(svg) {
    color: #ffae6e;
  }
  .toast.bad :global(svg) {
    color: #ff7d74;
  }
</style>
