<script module lang="ts">
  import type { WorkbenchMeta } from '../../../workbench/types';

  export const meta: WorkbenchMeta = {
    title: 'UI / Button',
    category: 'ui',
    description: 'Primary UI button primitive across visual variants, sizes, and states.',
    variants: ['variants', 'sizes', 'states'] as const,
    needs: [] as const,
    width: 640
  };
</script>

<script lang="ts">
  import type { WorkbenchStoryProps } from '../../../workbench/types';
  import Button from './Button.svelte';

  let { variant, sandbox }: WorkbenchStoryProps = $props();

  const buttonVariants = ['primary', 'secondary', 'danger', 'ghost', 'subtle'] as const;
  const buttonSizes = ['xs', 'sm', 'md'] as const;

  let clickCount = $state(0);

  function logVariantClick(btnVariant: (typeof buttonVariants)[number]) {
    sandbox.logAction('click', { variant: btnVariant });
  }

  function logSizeClick(
    btnVariant: 'primary' | 'secondary',
    btnSize: (typeof buttonSizes)[number]
  ) {
    sandbox.logAction('click', { variant: btnVariant, size: btnSize });
  }

  function handleCounterClick() {
    clickCount += 1;
    sandbox.logAction('click', { state: 'interactive', count: clickCount });
  }
</script>

<div class="story-stack">
  {#if variant === 'variants'}
    <div class="row">
      {#each buttonVariants as btnVariant (btnVariant)}
        <Button variant={btnVariant} onclick={() => logVariantClick(btnVariant)}>
          {btnVariant}
        </Button>
      {/each}
    </div>
  {:else if variant === 'sizes'}
    <div class="group">
      <div class="row">
        {#each buttonSizes as btnSize (btnSize)}
          <Button
            variant="primary"
            size={btnSize}
            onclick={() => logSizeClick('primary', btnSize)}
          >
            Primary {btnSize}
          </Button>
        {/each}
      </div>
      <div class="row">
        {#each buttonSizes as btnSize (btnSize)}
          <Button
            variant="secondary"
            size={btnSize}
            onclick={() => logSizeClick('secondary', btnSize)}
          >
            Secondary {btnSize}
          </Button>
        {/each}
      </div>
    </div>
  {:else}
    <div class="row">
      <Button
        variant="secondary"
        active={true}
        onclick={() => sandbox.logAction('click', { state: 'active' })}
      >
        Active
      </Button>
      <Button
        variant="primary"
        loading={true}
        onclick={() => sandbox.logAction('click', { state: 'loading' })}
      >
        Saving…
      </Button>
      <Button
        variant="secondary"
        disabled={true}
        onclick={() => sandbox.logAction('click', { state: 'disabled' })}
      >
        Disabled
      </Button>
      <Button variant="primary" onclick={handleCounterClick}>
        Clicked {clickCount} {clickCount === 1 ? 'time' : 'times'}
      </Button>
    </div>
  {/if}
</div>

<style>
  .story-stack {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .group {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
  }
</style>
