<script lang="ts">
  import Mark from '../components/Mark.svelte';
  import Icon from '../components/Icon.svelte';
  import { ui } from '../lib/store.svelte';
</script>

<section class="welcome">
  <div class="hero">
    <Mark size={112} />
    <h1>Save your Figma life.</h1>
    <p>Archive your Figma work to your computer before downgrading or deleting your account.</p>
    <button class="btn primary large" onclick={() => (ui.view = 'connect')}>
      Connect Figma <span class="disc"><Icon name="arrow" /></span>
    </button>
  </div>
  <ul class="promises">
    <li>
      <span class="ico"><Icon name="lock" /></span>
      <b>Private by design</b>
      <span>Figma → your computer. Nothing else: no accounts, no cloud, no tracking.</span>
    </li>
    <li>
      <span class="ico"><Icon name="photos" /></span>
      <b>Browsable forever</b>
      <span>An archive that opens in any browser, years from now, without Figma.</span>
    </li>
    <li>
      <span class="ico"><Icon name="refresh" /></span>
      <b>Leave it running</b>
      <span>Close Bigma whenever you like. It picks up exactly where it stopped.</span>
    </li>
  </ul>
</section>

<style>
  .welcome {
    height: 100%;
    display: grid;
    grid-template-rows: 1fr auto;
    padding: 20px 56px 0;
  }
  .hero {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    text-align: center;
  }
  h1 {
    font-size: 64px;
    line-height: 1;
    margin: 40px 0 16px;
    letter-spacing: -0.045em;
    color: var(--ink);
  }
  p {
    margin: 0 0 32px;
    max-width: 460px;
    font-size: 16.5px;
    color: var(--muted);
    line-height: 1.5;
  }
  .promises {
    list-style: none;
    margin: 0 -56px;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    border-top: 1px solid var(--ink);
  }
  .promises li {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 18px 28px 26px;
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--muted);
  }
  .promises li + li {
    border-left: 1px solid var(--line-2);
  }
  .promises b {
    font-size: 13.5px;
    font-weight: 600;
    color: var(--ink);
  }
  .ico {
    width: 30px;
    height: 30px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    background: var(--ink);
    color: #fff;
    margin-bottom: 10px;
  }
  .ico :global(svg) {
    width: 16px;
    height: 16px;
  }
</style>
