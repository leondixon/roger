<script lang="ts">
  interface Props {
    size?: number;
    /** When set, the spinner is announced; otherwise it is decorative. */
    label?: string;
  }

  let { size = 14, label }: Props = $props();
</script>

<span
  class="ui-spinner"
  role={label ? 'status' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : true}
  style:width="{size}px"
  style:height="{size}px"
></span>

<style>
  .ui-spinner {
    display: inline-block;
    flex: none;
    box-sizing: border-box;
    border-radius: 50%;
    border: max(1.5px, 0.14em) solid currentColor;
    border-right-color: transparent;
    opacity: 0.75;
    vertical-align: middle;
    animation: ui-spin var(--dur-spin, 1s) linear infinite;
  }

  @keyframes ui-spin {
    to { transform: rotate(360deg); }
  }

  @media (prefers-reduced-motion: reduce) {
    .ui-spinner {
      animation-duration: calc(var(--dur-spin, 1s) * 3);
    }
  }
</style>
