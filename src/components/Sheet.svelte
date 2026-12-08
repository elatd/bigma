<script lang="ts">
  import type { Snippet } from 'svelte';
  import { fade, fly } from 'svelte/transition';
  import Icon from './Icon.svelte';

  let {
    title,
    subtitle = '',
    width = 660,
    onclose,
    children,
    footer,
  }: { title: string; subtitle?: string; width?: number; onclose: () => void; children: Snippet; footer?: Snippet } = $props();
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onclose()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" transition:fade={{ duration: 140 }} onclick={onclose}></div>
<div class="sheet" style="--w:{width}px" role="dialog" aria-modal="true" aria-label={title} transition:fly={{ y: 14, duration: 220, opacity: 0 }}>
  <header>
    <div>
      <h2>{title}</h2>
      {#if subtitle}<p class="muted">{subtitle}</p>{/if}
    </div>
    <button class="close" onclick={onclose} aria-label="Close"><Icon name="x" size={16} /></button>
  </header>
  <div class="body scroll">{@render children()}</div>
  {#if footer}<footer>{@render footer()}</footer>{/if}
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    background: rgba(40, 40, 40, 0.32);
  }
  .sheet {
    position: fixed;
    z-index: 41;
    left: 50%;
    top: 50%;
    width: min(var(--w), calc(100vw - 48px));
    max-height: calc(100vh - 96px);
    transform: translate(-50%, -50%);
    display: flex;
    flex-direction: column;
    background: var(--surface);
    border: 1px solid var(--line-2);
    border-radius: var(--r-lg);
    box-shadow: 0 30px 70px -30px rgba(0, 0, 0, 0.45);
  }
  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 20px;
    padding: 20px 22px 16px;
    border-bottom: 1px solid var(--line);
  }
  h2 {
    font-size: 20px;
  }
  header p {
    margin: 3px 0 0;
    font-size: 13px;
  }
  .close {
    width: 30px;
    height: 30px;
    border-radius: 6px;
    border: 1px solid var(--line);
    background: var(--surface-2);
    color: var(--muted);
    display: grid;
    place-items: center;
    flex: none;
  }
  .close:hover {
    background: var(--field);
    color: var(--ink);
  }
  .body {
    padding: 16px 22px 22px;
    min-height: 0;
  }
  footer {
    padding: 14px 22px;
    border-top: 1px solid var(--line);
    display: flex;
    gap: 8px;
    justify-content: flex-end;
    align-items: center;
  }
</style>
