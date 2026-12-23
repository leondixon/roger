<script lang="ts">
  interface Props {
    brand: 'claude' | 'gemini';
    size?: number;
  }

  let { brand, size = 14 }: Props = $props();

  const gradientId = `gemini-grad-${Math.random().toString(36).slice(2, 9)}`;

  // Uneven ray lengths mimic the hand-drawn feel of the Claude spark mark.
  const CLAUDE_RAYS = [10.5, 9, 10, 8.6, 10.4, 9.2, 10.2, 8.8, 10.5, 9.1, 9.8, 8.7].map(
    (length, i) => ({ length, angle: i * 30 + (i % 2 ? 4 : 0) })
  );
</script>

{#if brand === 'claude'}
  <svg
    class="brand-logo"
    viewBox="0 0 24 24"
    width={size}
    height={size}
    aria-hidden="true"
  >
    <g fill="var(--brand-claude)">
      {#each CLAUDE_RAYS as ray (ray.angle)}
        <rect
          x="11"
          y={12 - ray.length}
          width="2"
          height={ray.length}
          rx="1"
          transform={`rotate(${ray.angle} 12 12)`}
        />
      {/each}
      <circle cx="12" cy="12" r="2.2" />
    </g>
  </svg>
{:else}
  <svg
    class="brand-logo"
    viewBox="0 0 24 24"
    width={size}
    height={size}
    aria-hidden="true"
  >
    <defs>
      <linearGradient id={gradientId} x1="0" y1="24" x2="24" y2="0" gradientUnits="userSpaceOnUse">
        <stop offset="0" stop-color="#1c7dff" />
        <stop offset="0.55" stop-color="#6f7cf6" />
        <stop offset="1" stop-color="#c084fc" />
      </linearGradient>
    </defs>
    <path
      fill={`url(#${gradientId})`}
      d="M12 0C12 6.63 17.37 12 24 12C17.37 12 12 17.37 12 24C12 17.37 6.63 12 0 12C6.63 12 12 6.63 12 0Z"
    />
  </svg>
{/if}

<style>
  .brand-logo {
    flex-shrink: 0;
    display: block;
  }
</style>
