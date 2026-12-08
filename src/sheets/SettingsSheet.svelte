<script lang="ts">
  import Icon from '../components/Icon.svelte';
  import Sheet from '../components/Sheet.svelte';
  import Teams from '../screens/Teams.svelte';
  import { A, refresh, toast, ui } from '../lib/store.svelte';

  const s = $derived(ui.snap);
  let confirmDisconnect = $state(false);

  async function changeFolder() {
    const picked = await A().chooseDestination();
    if (!picked) return;
    try {
      ui.snap = await A().setDestination(picked);
      toast('Archive folder changed');
    } catch (e) {
      toast(String(e), 'bad');
    }
  }

  async function setDeep(v: boolean) {
    await A().setOptions({ deep: v });
    await refresh();
  }

  async function disconnect() {
    await A().disconnect();
    await refresh();
    ui.sheet = null;
    ui.view = 'connect';
  }
</script>

<Sheet title="Options" subtitle="Everything here is optional — the defaults are what most people want." width={700} onclose={() => (ui.sheet = null)}>
  <section>
    <h3 class="label">What to archive</h3>
    <Teams embedded={true} />
  </section>

  <section>
    <h3 class="label">Archive folder</h3>
    <div class="row">
      <Icon name="folder" />
      <span class="grow selectable">{s?.prettyDestination}</span>
      <button class="btn small" onclick={() => A().revealArchive()}>Show</button>
      <button class="btn small" onclick={changeFolder}>Change…</button>
    </div>
  </section>

  <section>
    <h3 class="label">Deep Archive</h3>
    <label class="toggle">
      <input type="checkbox" checked={s?.deep} onchange={(e) => setDeep((e.currentTarget as HTMLInputElement).checked)} />
      <span class="sw"></span>
      <span class="grow">
        <b>Also save the full design data of named versions</b>
        <span>The version list is always saved. This adds a complete copy of every <i>named</i> version (up to 40 per file). It uses more of Figma’s download allowance, so archiving takes longer.</span>
      </span>
    </label>
  </section>

  <section>
    <h3 class="label">Figma account</h3>
    <div class="row">
      <Icon name="key" />
      <span class="grow">{s?.user ? `Connected as ${s.user.handle}${s.user.email ? ` (${s.user.email})` : ''}` : 'Not connected'}</span>
      {#if confirmDisconnect}
        <button class="btn small quiet" onclick={() => (confirmDisconnect = false)}>Keep</button>
        <button class="btn small" onclick={disconnect}>Remove token</button>
      {:else}
        <button class="btn small" onclick={() => (confirmDisconnect = true)}>Disconnect…</button>
      {/if}
    </div>
    {#if confirmDisconnect}<p class="faint note">Removes the token from your keychain. Your archive stays exactly as it is.</p>{/if}
  </section>

  <section class="privacy">
    <Icon name="lock" />
    <p><b>Private by design.</b> Bigma talks only to Figma’s API and Figma’s file storage, and writes only to your archive folder. No analytics, no telemetry, no accounts, no cloud. Bigma {s?.version}.</p>
  </section>
</Sheet>

<style>
  section {
    padding: 16px 0;
    border-bottom: 1px solid var(--line);
  }
  section:first-child {
    padding-top: 2px;
  }
  section:last-child {
    border-bottom: 0;
    padding-bottom: 0;
  }
  h3 {
    margin-bottom: 12px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    color: var(--muted);
  }
  .row span {
    color: var(--ink);
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .note {
    font-size: 12.5px;
    margin: 8px 0 0 30px;
  }
  .toggle {
    display: flex;
    gap: 14px;
    align-items: flex-start;
  }
  .toggle input {
    position: absolute;
    opacity: 0;
    pointer-events: none;
  }
  .sw {
    width: 40px;
    height: 22px;
    border-radius: 6px;
    background: var(--well);
    border: 1px solid var(--line-2);
    position: relative;
    flex: none;
    transition: background 0.15s, border-color 0.15s;
    margin-top: 2px;
  }
  .sw::after {
    content: '';
    position: absolute;
    left: 2px;
    top: 2px;
    width: 16px;
    height: 16px;
    border-radius: 4px;
    background: #fff;
    border: 1px solid var(--line-2);
    box-sizing: border-box;
    transition: transform 0.18s var(--ease);
  }
  .toggle input:checked + .sw {
    background: var(--accent);
    border-color: var(--accent);
  }
  .toggle input:checked + .sw::after {
    transform: translateX(18px);
    border-color: #fff;
  }
  .toggle input:focus-visible + .sw {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .toggle .grow {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 12.5px;
    color: var(--muted);
  }
  .toggle b {
    color: var(--ink);
    font-size: 14px;
    font-weight: 600;
  }
  .privacy {
    display: flex;
    gap: 12px;
    color: var(--muted);
    font-size: 12.5px;
  }
  .privacy p {
    margin: 0;
  }
  .privacy b {
    color: var(--ink);
    font-weight: 600;
  }
</style>
