<script lang="ts">
  import { isElectron, isMac } from './platform';

  let brandIconFailed = $state(false);
</script>

<header
  class="app-titlebar"
  class:mac-inset={isElectron && isMac}
  aria-label="Application title bar"
>
  <span class="brand-wrap">
    {#if !brandIconFailed}
      <img
        class="brand-icon"
        src="./icon.png"
        alt=""
        aria-hidden="true"
        width="20"
        height="20"
        draggable="false"
        onerror={() => (brandIconFailed = true)}
      />
    {/if}
    <span class="brand-name">Roger</span>
  </span>
</header>

<style>
  .app-titlebar {
    position: relative;
    height: 44px;
    flex-shrink: 0;
    display: flex;
    align-items: center;
    padding: 0 12px 0 16px;
    background: var(--bg-sidebar);
    user-select: none;
    -webkit-app-region: drag;
  }

  .app-titlebar.mac-inset {
    padding-left: 88px;
  }

  .brand-wrap {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 7px;
  }

  .brand-icon {
    width: 20px;
    height: 20px;
    border-radius: 5px;
    object-fit: cover;
    image-rendering: pixelated;
    box-shadow: 0 0 0 1px var(--border-medium);
  }

  .brand-name {
    font-size: 13.5px;
    font-weight: 700;
    color: var(--text-strong);
    letter-spacing: -0.02em;
  }

  @media (max-width: 680px) {
    .brand-name {
      display: none;
    }
  }
</style>
