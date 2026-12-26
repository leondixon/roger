<script lang="ts">
  import { untrack } from 'svelte';
  import { Minimize2 } from 'lucide-svelte';
  import { registerEscapeLayer } from '../../escapeStack';
  import { resolveCrewIdentities, type CrewThreadIdentity } from '../../orchestratorCrew';
  import { OrbitEngine, ROGER_HIT, botHit, planetHit, type OrbitView } from '../../orbit25/engine';
  import type { OrbitBot, OrbitWorld } from '../../orbit25/world';
  import { perfStore } from '../../stores/perf.svelte';

  interface Props {
    world: OrbitWorld;
    isQuiet?: boolean;
    identities: Readonly<Record<string, CrewThreadIdentity>>;
    forging?: boolean;
    hasReply?: boolean;
    dispatchSeq?: number;
    sideInset?: number;
    isCardOpen?: boolean;
    liftedChrome?: boolean;
    hoveredTaskId?: string | null;
    showHoverTip?: boolean;
    selectedTaskId?: string | null;
    isMerged: (taskId: string) => boolean;
    statusLabel: (taskId: string) => string;
    onHoverThread?: (taskId: string | null) => void;
    onOpenThread: (taskId: string) => void;
    onAttachThread?: (taskId: string) => void;
    onOpenReply?: () => void;
    onFocusRepo?: (projectId: string | null) => void;
  }

  let {
    world,
    isQuiet = false,
    identities,
    forging = false,
    hasReply = false,
    dispatchSeq = 0,
    sideInset = 0,
    isCardOpen = false,
    liftedChrome = false,
    hoveredTaskId = null,
    showHoverTip = true,
    selectedTaskId = null,
    isMerged,
    statusLabel,
    onHoverThread,
    onOpenThread,
    onAttachThread,
    onOpenReply,
    onFocusRepo
  }: Props = $props();

  const DRAG_THRESHOLD_PX = 5;
  const TURN_PER_PX = 0.004;

  let canvasEl = $state<HTMLCanvasElement | null>(null);
  let engine = $state.raw<OrbitEngine | null>(null);
  let pickedPlanetId = $state<string | null>(null);
  let hoveredPlanetId = $state<string | null>(null);
  let dragging = $state(false);
  let drag: { pointerId: number; startX: number; lastX: number; direction: 1 | -1 } | null = null;
  let suppressClick = false;

  // why: the dock only names working and waiting threads; sleeping and failed bots need a face here too.
  let previousIdentities: Record<string, CrewThreadIdentity> = {};
  const botIdentities = $derived.by(() => {
    const next = resolveCrewIdentities(
      world.bots.map((b) => b.taskId),
      { ...previousIdentities, ...identities }
    );
    previousIdentities = next;
    return next;
  });

  const pickedPlanet = $derived(world.planets.find((p) => p.id === pickedPlanetId) ?? null);

  const view = $derived<OrbitView>({
    isQuiet,
    sideInset,
    liftedChrome,
    hoveredTaskId,
    hoveredPlanetId,
    selectedTaskId,
    focusedPlanetId: pickedPlanet?.id ?? null,
    hasReply,
    forging
  });

  $effect(() => {
    if (!canvasEl) return;
    const next = new OrbitEngine(canvasEl, untrack(() => view));
    engine = next;
    next.start();
    return () => next.stop();
  });

  $effect(() => engine?.setView(view));

  $effect(() => engine?.setRecorder(perfStore.recorder));

  let lastDispatchSeq = untrack(() => dispatchSeq);
  $effect(() => {
    if (dispatchSeq > lastDispatchSeq) {
      lastDispatchSeq = dispatchSeq;
      engine?.triggerRogerNod();
    }
  });

  $effect(() =>
    engine?.sync(world, botIdentities, (id) => (untrack(() => isMerged(id)) ? 'merged' : 'closed'))
  );

  $effect(() => {
    if (isCardOpen) pickedPlanetId = null;
  });

  $effect(() => {
    if (!pickedPlanet) return;
    return untrack(() => registerEscapeLayer('orbit25-planet', () => pickPlanet(null)));
  });

  function hitTarget(node: HTMLElement, key: string) {
    let release: (() => void) | undefined;
    $effect(() => {
      release = engine?.registerHit(key, node);
      return () => release?.();
    });
  }

  function pickPlanet(id: string | null) {
    pickedPlanetId = id;
    onFocusRepo?.(id);
  }

  function handleBotClick(bot: OrbitBot, e: MouseEvent) {
    if (suppressClick) return;
    if (e.shiftKey && onAttachThread) onAttachThread(bot.taskId);
    else onOpenThread(bot.taskId);
  }

  function handlePlanetClick(id: string) {
    if (suppressClick) return;
    pickPlanet(pickedPlanetId === id ? null : id);
  }

  function handleSkyClick() {
    if (!suppressClick && pickedPlanetId) pickPlanet(null);
  }

  function handlePointerDown(e: PointerEvent) {
    suppressClick = false;
    if (e.button !== 0 || !canvasEl) return;
    const box = canvasEl.getBoundingClientRect();
    // why: the far side of a turntable moves the opposite way to the near side.
    const isFarSide = e.clientY < box.top + box.height / 2;
    drag = { pointerId: e.pointerId, startX: e.clientX, lastX: e.clientX, direction: isFarSide ? 1 : -1 };
  }

  function handlePointerMove(e: PointerEvent) {
    if (!canvasEl) return;
    const box = canvasEl.getBoundingClientRect();
    engine?.setPointer(
      ((e.clientX - box.left) / box.width) * 2 - 1,
      ((e.clientY - box.top) / box.height) * 2 - 1
    );
    if (!drag || drag.pointerId !== e.pointerId) return;
    if (!dragging && Math.abs(e.clientX - drag.startX) > DRAG_THRESHOLD_PX) {
      dragging = true;
      suppressClick = true;
    }
    if (!dragging) return;
    engine?.turnBy((e.clientX - drag.lastX) * TURN_PER_PX * drag.direction);
    drag.lastX = e.clientX;
  }

  function endDrag() {
    drag = null;
    dragging = false;
  }
</script>

<svelte:window onpointermove={handlePointerMove} onpointerup={endDrag} onpointercancel={endDrag} />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="orbit25" class:dragging class:suppress-hover-tip={!showHoverTip} onpointerdown={handlePointerDown}>
  <!-- svelte-ignore a11y_click_events_have_key_events -->
  <canvas bind:this={canvasEl} aria-hidden="true" onclick={handleSkyClick}></canvas>

  {#each world.planets as planet (planet.id)}
    <button
      type="button"
      class="hit planet"
      aria-pressed={pickedPlanetId === planet.id}
      aria-label={`${planet.name}, ${planet.threadCount} ${planet.threadCount === 1 ? 'thread' : 'threads'}. Bring forward`}
      use:hitTarget={planetHit(planet.id)}
      onpointerenter={() => (hoveredPlanetId = planet.id)}
      onpointerleave={() => (hoveredPlanetId = null)}
      onfocus={() => (hoveredPlanetId = planet.id)}
      onblur={() => (hoveredPlanetId = null)}
      onclick={() => handlePlanetClick(planet.id)}
    >
      <span class="planet-name">{planet.name}<small>{planet.threadCount}</small></span>
    </button>
  {/each}

  {#each world.bots as bot (bot.taskId)}
    {@const name = botIdentities[bot.taskId].botName}
    <button
      type="button"
      class="hit"
      aria-label={`${name}, ${bot.title}, ${statusLabel(bot.taskId)}`}
      use:hitTarget={botHit(bot.taskId)}
      onpointerenter={() => onHoverThread?.(bot.taskId)}
      onpointerleave={() => onHoverThread?.(null)}
      onfocus={() => onHoverThread?.(bot.taskId)}
      onblur={() => onHoverThread?.(null)}
      onclick={(e) => handleBotClick(bot, e)}
    >
      <span class="tip">
        <strong>{bot.title}</strong>
        <span>{name} · {statusLabel(bot.taskId)}</span>
      </span>
    </button>
  {/each}

  {#if hasReply && onOpenReply}
    <button
      type="button"
      class="hit"
      aria-label="Roger replied. Open the reply"
      use:hitTarget={ROGER_HIT}
      onclick={() => {
        if (!suppressClick) onOpenReply?.();
      }}
    ></button>
  {/if}

  {#if pickedPlanet}
    <button type="button" class="whole-system" onclick={() => pickPlanet(null)}>
      <Minimize2 size={11} aria-hidden="true" />
      <span>Whole system</span>
    </button>
  {/if}
</div>

<style>
  .orbit25 {
    position: absolute;
    inset: 0;
    overflow: hidden;
    isolation: isolate;
    cursor: grab;
    touch-action: none;
  }

  .orbit25.dragging,
  .orbit25.dragging .hit {
    cursor: grabbing;
  }

  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  .hit {
    position: absolute;
    top: 0;
    left: 0;
    padding: 0;
    border: 0;
    border-radius: var(--radius-md);
    background: none;
    font: inherit;
    cursor: pointer;
  }

  .hit:global(.tucked) {
    display: none;
  }

  .hit:focus-visible,
  .whole-system:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  .planet-name {
    position: absolute;
    top: 100%;
    left: 50%;
    transform: translateX(-50%);
    padding: 2px 6px;
    color: var(--text-primary);
    font-size: var(--text-xs);
    font-weight: 600;
    white-space: nowrap;
    text-shadow:
      0 0 4px var(--bg-chat),
      0 0 4px var(--bg-chat),
      0 1px 2px var(--bg-chat);
    pointer-events: none;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .planet-name small {
    margin-left: 5px;
    color: var(--text-secondary);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    font-weight: 500;
  }

  .planet:global(.muted) .planet-name {
    opacity: 0;
  }

  .tip {
    position: absolute;
    top: calc(100% + 8px);
    left: 50%;
    z-index: 1;
    display: grid;
    width: max-content;
    max-width: 230px;
    padding: 6px 10px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--glass-pill-bg);
    box-shadow: var(--shadow-pop);
    color: var(--text-secondary);
    font-size: var(--text-xs);
    text-align: left;
    transform: translateX(calc(-50% + var(--tip-shift, 0px)));
    opacity: 0;
    pointer-events: none;
  }

  .tip strong {
    color: var(--text-primary);
    font-weight: 600;
  }

  .orbit25:not(.suppress-hover-tip) .hit:global(.hovered) .tip,
  .hit:hover .tip,
  .hit:focus-visible .tip {
    opacity: 1;
  }

  .whole-system {
    position: absolute;
    top: 50px;
    left: 18px;
    z-index: 1000;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 11px;
    border: 1px solid var(--border-subtle);
    border-radius: 999px;
    background: var(--glass-pill-bg);
    color: var(--text-secondary);
    font: inherit;
    font-size: var(--text-xs);
    font-weight: 500;
    cursor: pointer;
  }

  .whole-system:hover {
    background: var(--glass-pill-hover);
    color: var(--text-primary);
  }
</style>
