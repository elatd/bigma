<script lang="ts">
  import Icon from './Icon.svelte';

  let { current }: { current: number } = $props();
  const labels = ['Connect Figma', 'Add teams', 'Choose a folder'];
</script>

<ol class="steps" aria-label="Setup steps">
  {#each labels as label, i}
    <li class:done={i < current} class:on={i === current} aria-current={i === current ? 'step' : undefined}>
      <span class="n">{#if i < current}<Icon name="check" size={12} />{:else}{i + 1}{/if}</span>
      {label}
    </li>
  {/each}
</ol>

<style>
  .steps {
    display: flex;
    align-items: center;
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 28px;
    padding: 0 11px 0 4px;
    border-radius: 6px;
    border: 1px solid var(--line-2);
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.07em;
    color: var(--faint);
  }
  li + li {
    margin-left: 24px;
  }
  li + li::before {
    content: '';
    position: absolute;
    right: calc(100% + 1px);
    top: 50%;
    width: 24px;
    height: 1px;
    background: var(--line-2);
  }
  .n {
    width: 20px;
    height: 20px;
    border-radius: 4px;
    display: grid;
    place-items: center;
    font-size: 11px;
    background: var(--surface-2);
    border: 1px solid var(--line);
    color: var(--muted);
  }
  li.on {
    background: var(--accent);
    border-color: var(--accent);
    color: #fff;
  }
  li.on .n {
    background: #fff;
    border-color: #fff;
    color: var(--accent);
  }
  li.done {
    background: var(--ink);
    border-color: var(--ink);
    color: #fff;
  }
  li.done .n {
    background: transparent;
    border-color: rgba(255, 255, 255, 0.35);
    color: #fff;
  }
  li.done + li::before,
  li.on + li::before {
    background: var(--ink);
  }
</style>
