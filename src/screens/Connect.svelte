<script lang="ts">
  import Icon from '../components/Icon.svelte';
  import Steps from '../components/Steps.svelte';
  import { A, refresh, startArchive, toast, ui } from '../lib/store.svelte';

  let token = $state('');
  let busy = $state(false);
  let error = $state('');
  let copied = $state(false);

  const scopes = [
    ['File content', 'file_content:read'],
    ['File metadata', 'file_metadata:read'],
    ['File versions', 'file_versions:read'],
    ['Comments', 'file_comments:read'],
    ['Folders', 'folders:read'],
    ['Current user', 'current_user:read'],
  ];

  async function connect(e?: Event) {
    e?.preventDefault();
    if (!token.trim() || busy) return;
    busy = true;
    error = '';
    try {
      const user = await A().connect(token.trim());
      token = '';
      const s = await refresh();
      toast(`Connected as ${user.handle || 'you'}`);
      const wasReconnect = ui.reconnect;
      ui.reconnect = false;
      if (wasReconnect && s.archive && (s.archive.runInterrupted || s.outcome?.kind === 'needsReconnect')) {
        await startArchive(true);
      } else if (!s.sources.length) ui.view = 'teams';
      else if (!s.hasChosenDestination) ui.view = 'destination';
      else if (s.archive?.lastSuccessfulArchiveAt) ui.view = 'done';
      else ui.view = 'destination';
    } catch (err) {
      error = String(err);
    } finally {
      busy = false;
    }
  }

  async function copyName() {
    try {
      await navigator.clipboard.writeText('Bigma archive');
      copied = true;
      setTimeout(() => (copied = false), 1600);
    } catch {
      /* clipboard unavailable */
    }
  }
</script>

<section class="connect">
  <div class="top">
    {#if ui.reconnect}
      <span class="pill warn"><Icon name="key" /> Token expired</span>
    {:else}
      <Steps current={0} />
    {/if}
  </div>
  <div class="cols">
    <div class="intro">
      <h1>{ui.reconnect ? 'Reconnect Figma' : 'Connect your Figma account'}</h1>
      {#if ui.reconnect}
        <p class="lead">Your Figma access token expired or was revoked — Figma tokens last at most 90 days. Make a new one the same way. Your archive and settings are safe, and Bigma continues where it stopped.</p>
      {:else}
        <p class="lead">Bigma uses a personal access token — a read-only key you create in Figma. It takes about a minute, and nothing else needs to be set up.</p>
      {/if}
      <ol class="how">
        <li>
          <span class="n">1</span>
          <div>
            <b>Open your Figma settings</b>
            <span class="muted">Account menu (top left) → <i>Settings</i> → <i>Security</i></span>
            <button class="btn small" onclick={() => A().openFigma('https://www.figma.com/settings')}>Open Figma settings <Icon name="external" size={14} /></button>
          </div>
        </li>
        <li>
          <span class="n">2</span>
          <div>
            <b>Choose “Generate new token”</b>
            <span class="muted">under <i>Personal access tokens</i>. Name it <button class="linkish" onclick={copyName}>Bigma archive{copied ? ' ✓' : ''}</button> and pick the longest expiry.</span>
          </div>
        </li>
        <li>
          <span class="n">3</span>
          <div>
            <b>Allow read-only access to</b>
            <span class="scopes">
              {#each scopes as [label, id]}<span class="scope" title={id}><Icon name="check" size={12} />{label}</span>{/each}
            </span>
          </div>
        </li>
        <li>
          <span class="n">4</span>
          <div><b>Generate, copy, and paste it here</b><span class="muted">Figma shows the token only once.</span></div>
        </li>
      </ol>
    </div>

    <form class="panel card" onsubmit={connect}>
      <label for="token" class="label">Personal access token</label>
      <input id="token" class="input mono" type="password" autocomplete="off" spellcheck="false" placeholder="figd_…" bind:value={token} disabled={busy} />
      {#if error}<p class="error" role="alert"><Icon name="alert" size={15} /> {error}</p>{/if}
      <button class="btn primary" type="submit" disabled={!token.trim() || busy}>
        {#if busy}<span class="spinner"></span> Checking with Figma…{:else}Connect{/if}
      </button>
      <p class="safe"><Icon name="lock" size={15} /> Stored only in your {navigator.platform.startsWith('Win') ? 'Windows Credential Manager' : 'Mac’s Keychain'}. Never written to a file, never sent anywhere but Figma.</p>
    </form>
  </div>
</section>

<style>
  .connect {
    height: 100%;
    padding: 20px 56px 36px;
    display: flex;
    flex-direction: column;
  }
  .top {
    display: flex;
    justify-content: center;
    margin-bottom: 30px;
  }
  .cols {
    flex: 1;
    display: grid;
    grid-template-columns: minmax(0, 1.2fr) minmax(300px, 0.9fr);
    gap: 48px;
    align-items: center;
    max-width: 980px;
    margin: 0 auto;
    width: 100%;
  }
  h1 {
    font-size: 38px;
    line-height: 1.05;
  }
  .lead {
    color: var(--muted);
    font-size: 15px;
    margin: 12px 0 24px;
    max-width: 520px;
  }
  .how {
    list-style: none;
    padding: 0;
    margin: 0;
    display: grid;
    border-top: 1px solid var(--ink);
  }
  .how li {
    display: flex;
    gap: 14px;
    padding: 13px 0;
    border-bottom: 1px solid var(--line-2);
  }
  .how li > div {
    display: flex;
    flex-direction: column;
    gap: 3px;
    align-items: flex-start;
    font-size: 13px;
  }
  .how b {
    font-size: 14px;
    font-weight: 600;
  }
  .how .btn {
    margin-top: 6px;
  }
  .n {
    width: 24px;
    height: 24px;
    border-radius: 6px;
    display: grid;
    place-items: center;
    background: var(--surface-2);
    border: 1px solid var(--line-2);
    color: var(--ink);
    font-weight: 600;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    flex: none;
  }
  .scopes {
    display: flex;
    flex-wrap: wrap;
    gap: 5px;
    margin-top: 4px;
  }
  .scope {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 24px;
    padding: 0 8px 0 6px;
    border-radius: var(--r-sm);
    background: var(--surface-2);
    border: 1px solid var(--line);
    font-size: 12px;
    color: var(--ink);
  }
  .scope :global(svg) {
    color: var(--accent);
  }
  .linkish {
    border: 0;
    background: none;
    padding: 0;
    color: var(--accent);
    font-weight: 600;
    text-decoration: underline;
    text-decoration-thickness: 1px;
    text-underline-offset: 3px;
  }
  .panel {
    padding: 24px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .mono {
    font-family: var(--mono);
    letter-spacing: 0.02em;
  }
  .error {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    margin: 0;
    padding: 10px 12px;
    border-radius: var(--r);
    background: var(--bad-bg);
    color: var(--ink);
    font-size: 13px;
  }
  .error :global(svg) {
    flex: none;
    margin-top: 2px;
    color: var(--bad);
  }
  .safe {
    display: flex;
    gap: 8px;
    margin: 6px 0 0;
    padding-top: 12px;
    border-top: 1px solid var(--line);
    font-size: 12.5px;
    color: var(--muted);
  }
  .safe :global(svg) {
    flex: none;
    margin-top: 1px;
  }
</style>
