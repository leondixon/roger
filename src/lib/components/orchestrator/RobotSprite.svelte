<script lang="ts" module>
  import { ROBOT_TICK_MS } from '../../robotFaces';

  let sharedTick = $state(0);
  let subscribers = 0;
  let timer: ReturnType<typeof setInterval> | null = null;

  function prefersReducedMotion(): boolean {
    return (
      typeof window !== 'undefined' &&
      typeof window.matchMedia === 'function' &&
      window.matchMedia('(prefers-reduced-motion: reduce)').matches
    );
  }

  function subscribeBeat(): () => void {
    subscribers += 1;
    if (!timer && typeof window !== 'undefined') {
      sharedTick = Math.floor(performance.now() / ROBOT_TICK_MS);
      timer = setInterval(() => {
        if (typeof document !== 'undefined' && document.hidden) return;
        sharedTick = Math.floor(performance.now() / ROBOT_TICK_MS);
      }, ROBOT_TICK_MS);
    }
    return () => {
      subscribers = Math.max(0, subscribers - 1);
      if (subscribers === 0 && timer) {
        clearInterval(timer);
        timer = null;
      }
    };
  }
</script>

<script lang="ts">
  import { untrack } from 'svelte';
  import {
    ROBOT_SPRITE_DEFS,
    ROGER_APP_AVATAR_PALETTE,
    type CrewBotPalette,
    type RobotSpriteId
  } from '../../orchestratorCrew';
  import {
    ROGER_NOD_TICKS,
    computeRobotFrameRects,
    resolveRobotInks,
    type RobotFaceState
  } from '../../robotFaces';

  interface Props {
    botId: RobotSpriteId;
    palette?: CrewBotPalette;
    state?: RobotFaceState;
    calm?: boolean;
    centered?: boolean;
    staticFrame?: boolean;
    nodSeq?: number;
    label?: string;
    class?: string;
  }

  let {
    botId,
    palette = ROGER_APP_AVATAR_PALETTE,
    state: faceState = 'idle',
    calm = false,
    centered = true,
    staticFrame = false,
    nodSeq = 0,
    label,
    class: className
  }: Props = $props();

  let lastNodSeq = untrack(() => nodSeq);
  let nodStartTick = $state<number | null>(null);

  const reduced = $derived(prefersReducedMotion());
  const needsClock = $derived(!staticFrame && !reduced && (faceState !== 'asleep' || nodStartTick !== null));

  $effect(() => {
    if (!needsClock) return;
    return subscribeBeat();
  });

  $effect(() => {
    const seq = nodSeq;
    untrack(() => {
      if (seq > lastNodSeq) {
        lastNodSeq = seq;
        if (!staticFrame && !reduced) {
          const nowTick = Math.floor(performance.now() / ROBOT_TICK_MS);
          sharedTick = nowTick;
          nodStartTick = nowTick;
        }
      }
    });
  });

  const activeNodStep = $derived.by(() => {
    if (nodStartTick === null) return null;
    const elapsed = sharedTick - nodStartTick;
    return elapsed >= 0 && elapsed < ROGER_NOD_TICKS ? elapsed : null;
  });

  $effect(() => {
    if (nodStartTick !== null && sharedTick - nodStartTick >= ROGER_NOD_TICKS) {
      nodStartTick = null;
    }
  });

  const effectiveState = $derived<RobotFaceState>(
    activeNodStep !== null ? 'roger_that' : faceState
  );
  const effectiveTick = $derived(
    activeNodStep !== null ? activeNodStep : staticFrame ? 0 : sharedTick
  );
  const def = $derived(ROBOT_SPRITE_DEFS[botId]);
  const inks = $derived(resolveRobotInks(palette, effectiveState, calm));
  const rects = $derived(
    computeRobotFrameRects(botId, effectiveState, effectiveTick, {
      reducedMotion: staticFrame || reduced
    })
  );
</script>

<svg
  class={className}
  viewBox={centered ? def.viewBox : '0 0 16 16'}
  shape-rendering="crispEdges"
  role={label ? 'img' : undefined}
  aria-label={label}
  aria-hidden={label ? undefined : 'true'}
>
  {#each rects as rect, i (i)}
    <rect
      x={rect.x}
      y={rect.y}
      width={rect.width}
      height={rect.height}
      fill={inks[rect.ink]}
    />
  {/each}
</svg>
