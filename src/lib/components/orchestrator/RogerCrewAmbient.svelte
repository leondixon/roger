<script lang="ts" module>
  let instanceSeq = 0;
</script>

<script lang="ts">
  import { untrack } from 'svelte';
  import {
    CREW_BOT_DEFS,
    INNER_RADIUS_DUAL,
    INNER_RADIUS_SINGLE,
    OUTER_RADIUS_DUAL,
    ROGER_APP_AVATAR_ANTENNA_TIP_RECTS,
    ROGER_APP_AVATAR_BODY_RECTS,
    ROGER_APP_AVATAR_PALETTE,
    ROGER_APP_AVATAR_VISOR_BAR,
    ROGER_APP_AVATAR_VISOR_CAVITY,
    STAGE_CENTER,
    STAGE_SIZE,
    computeOrbitLayout,
    computeTrailArc,
    resolveCrewIdentities,
    type CrewThreadIdentity,
    type OrbitSlotLayout
  } from '../../orchestratorCrew';
  import {
    FORGE_RETRACT_MS,
    INITIAL_FORGE_STATE,
    getDeployTimings,
    reduceForgeState,
    type ForgeDeployItem,
    type ForgeEvent,
    type ForgeMachineState
  } from '../../orchestratorForge';
  import type { OrchTask } from '../../types';

  interface Props {
    tasks: readonly OrchTask[];
    identities?: Readonly<Record<string, CrewThreadIdentity>>;
    /** True from the instant a prompt is submitted until the Orchestrator finishes dispatching. */
    forging?: boolean;
    /** Optional monotonic counter bumped on each prompt submission to start a fresh forge wave mid-stream. */
    dispatchSeq?: number;
    hoveredTaskId?: string | null;
    onHoverThread?: (taskId: string | null) => void;
    onOpenThread: (taskId: string) => void;
    onAttachThread?: (taskId: string) => void;
  }

  interface ExitingBot {
    key: string;
    taskId: string;
    identity: CrewThreadIdentity;
    layout: OrbitSlotLayout;
  }

  // Six rhythmic welding sparks fired periodically during Phase 1 continuous fabrication
  const FORGING_LOOP_SPARKS = [
    { dx: -22, dy: -13, rot: -30, delay: 160, tone: 'amber', len: 6 },
    { dx: 24, dy: -11, rot: 26, delay: 220, tone: 'cyan', len: 7 },
    { dx: -18, dy: 12, rot: -146, delay: 760, tone: 'cyan', len: 5 },
    { dx: 20, dy: 13, rot: 148, delay: 820, tone: 'amber', len: 6 },
    { dx: -25, dy: -1, rot: -176, delay: 480, tone: 'amber', len: 5 },
    { dx: 25, dy: 0, rot: 4, delay: 1080, tone: 'cyan', len: 6 }
  ] as const;

  // Eight precision welding sparks bursting radially on Phase 2 completion stamp
  const DEPLOY_WELD_SPARKS = [
    { dx: -26, dy: -16, rot: -32, delay: 50, tone: 'amber', len: 7 },
    { dx: 27, dy: -14, rot: 28, delay: 65, tone: 'cyan', len: 8 },
    { dx: -22, dy: 14, rot: -148, delay: 85, tone: 'cyan', len: 6 },
    { dx: 24, dy: 15, rot: 146, delay: 75, tone: 'amber', len: 7 },
    { dx: -14, dy: -24, rot: -62, delay: 110, tone: 'amber', len: 5 },
    { dx: 15, dy: -23, rot: 60, delay: 120, tone: 'accent', len: 6 },
    { dx: -30, dy: -2, rot: -176, delay: 135, tone: 'accent', len: 6 },
    { dx: 30, dy: 1, rot: 4, delay: 125, tone: 'amber', len: 5 }
  ] as const;

  const RELEASE_POP_MS = 460;
  const DISPATCH_PULSE_MS = 650;
  const EXIT_RETIRE_MS = 290;

  let {
    tasks,
    identities,
    forging = false,
    dispatchSeq: promptDispatchSeq = 0,
    hoveredTaskId = undefined,
    onHoverThread,
    onOpenThread,
    onAttachThread
  }: Props = $props();

  const uid = `rca-${++instanceSeq}`;

  let localHoveredId = $state<string | null>(null);
  let forgeState = $state<ForgeMachineState>(INITIAL_FORGE_STATE);
  let justForgedIds = $state<Record<string, boolean>>({});
  let exitingBots = $state<ExitingBot[]>([]);
  let rippleSeq = $state(0);
  let rippleActive = $state(false);

  const activeHoveredId = $derived(hoveredTaskId !== undefined ? hoveredTaskId : localHoveredId);

  function setHover(id: string | null) {
    localHoveredId = id;
    onHoverThread?.(id);
  }

  let previousIdentities: Record<string, CrewThreadIdentity> = {};
  let initialized = false;
  let lastPromptDispatchSeq = untrack(() => promptDispatchSeq);
  let prevTaskIds = new Set<string>();
  let prevLayoutById = new Map<string, OrbitSlotLayout>();
  let prevIdentityById = new Map<string, CrewThreadIdentity>();
  let exitSeqCounter = 0;
  const pendingTimers = new Set<ReturnType<typeof setTimeout>>();

  const taskIds = $derived(tasks.map((t) => t.id));
  const activeCount = $derived(tasks.length);
  const useTwoRings = $derived(activeCount > 3);
  const innerRadius = $derived(useTwoRings ? INNER_RADIUS_DUAL : INNER_RADIUS_SINGLE);

  const heldTaskIdSet = $derived(new Set(forgeState.heldTaskIds));
  const isForgeVisible = $derived(forgeState.phase !== 'idle');
  const isForgeActive = $derived(
    forgeState.phase === 'forging' || forgeState.phase === 'deploying'
  );
  const nextForgeRadius = $derived(activeCount >= 3 ? OUTER_RADIUS_DUAL : INNER_RADIUS_SINGLE);
  const forgeY = $derived(
    STAGE_CENTER - (forgeState.currentDeploy?.targetRadius ?? nextForgeRadius)
  );
  const forgeAccent = $derived(forgeState.currentDeploy?.identity.accent ?? '#38bdf8');
  const blueprintDef = $derived(
    forgeState.currentDeploy
      ? CREW_BOT_DEFS[forgeState.currentDeploy.identity.botId]
      : CREW_BOT_DEFS.envoy
  );

  const crewIdentities = $derived.by(() => {
    if (identities) return identities;
    const next = resolveCrewIdentities(taskIds, previousIdentities);
    previousIdentities = next;
    return next;
  });

  const orbitLayouts = $derived(computeOrbitLayout(taskIds));

  const layoutById = $derived.by(() => {
    const map: Record<string, OrbitSlotLayout> = {};
    for (const slot of orbitLayouts) map[slot.id] = slot;
    return map;
  });

  const taskById = $derived.by(() => {
    const map: Record<string, OrchTask> = {};
    for (const t of tasks) map[t.id] = t;
    return map;
  });

  const stageAriaLabel = $derived.by(() => {
    if (isForgeActive) {
      return activeCount > 0
        ? `Roger forging a new thread alongside ${activeCount} active ${activeCount === 1 ? 'thread' : 'threads'}`
        : 'Roger forging a new thread';
    }
    return activeCount > 0
      ? `Roger orchestrating ${activeCount} active ${activeCount === 1 ? 'thread' : 'threads'}`
      : 'Roger standing by';
  });

  function scheduleTimer(fn: () => void, delayMs: number): ReturnType<typeof setTimeout> {
    const id = setTimeout(() => {
      pendingTimers.delete(id);
      fn();
    }, delayMs);
    pendingTimers.add(id);
    return id;
  }

  function prefersReducedMotion(): boolean {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
    return window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  }

  function triggerDispatchRipple() {
    rippleSeq += 1;
    rippleActive = true;
    const seq = rippleSeq;
    scheduleTimer(() => {
      if (rippleSeq === seq) rippleActive = false;
    }, DISPATCH_PULSE_MS);
  }

  function applyForgeEvent(event: ForgeEvent) {
    const { state: nextState, effects } = reduceForgeState(forgeState, event);
    forgeState = nextState;

    for (const effect of effects) {
      if (effect.kind === 'schedule_deploy') {
        const { releaseMs, stageMs } = getDeployTimings(effect.fromIdle);
        scheduleTimer(() => {
          applyForgeEvent({
            kind: 'deploy_released',
            deploySeq: effect.deploySeq,
            taskId: effect.taskId
          });
        }, releaseMs);
        scheduleTimer(() => {
          applyForgeEvent({
            kind: 'deploy_finished',
            deploySeq: effect.deploySeq
          });
        }, stageMs);
      } else if (effect.kind === 'schedule_retract') {
        scheduleTimer(() => {
          applyForgeEvent({
            kind: 'retract_finished',
            gantrySeq: effect.gantrySeq
          });
        }, FORGE_RETRACT_MS);
      } else if (effect.kind === 'emit_release_pop') {
        const taskId = effect.taskId;
        justForgedIds = { ...justForgedIds, [taskId]: true };
        triggerDispatchRipple();
        scheduleTimer(() => {
          if (justForgedIds[taskId]) {
            const { [taskId]: _popped, ...restPop } = justForgedIds;
            justForgedIds = restPop;
          }
        }, RELEASE_POP_MS);
      }
    }
  }

  // Phase 1 trigger: react immediately to prompt submission / dispatcher busy state.
  $effect(() => {
    const activeForging = Boolean(forging);
    const seq = promptDispatchSeq;

    untrack(() => {
      const reduced = prefersReducedMotion();
      const newPromptDispatched = seq > lastPromptDispatchSeq;
      lastPromptDispatchSeq = seq;

      if (newPromptDispatched && activeForging) {
        applyForgeEvent({ kind: 'dispatch_started', reducedMotion: reduced });
        return;
      }

      if (activeForging !== forgeState.isForgingInput) {
        applyForgeEvent({ kind: 'set_forging', forging: activeForging, reducedMotion: reduced });
      }
    });
  });

  // Phase 2 trigger: detect newly spawned & finished working threads to stamp/release or retire bots.
  $effect(() => {
    const currentIds = taskIds;
    const currentIdentities = crewIdentities;
    const currentLayouts = layoutById;

    untrack(() => {
      const currentSet = new Set(currentIds);

      if (!initialized) {
        initialized = true;
        prevTaskIds = currentSet;
        prevLayoutById = new Map(Object.entries(currentLayouts));
        prevIdentityById = new Map(Object.entries(currentIdentities));
        return;
      }

      const reduced = prefersReducedMotion();

      // 1. Newly spawned threads -> transition forge smoothly into Phase 2 release/deploy
      const spawned: ForgeDeployItem[] = [];
      for (const id of currentIds) {
        if (!prevTaskIds.has(id)) {
          const identity = currentIdentities[id];
          const layout = currentLayouts[id];
          if (identity && layout) {
            spawned.push({ taskId: id, identity, targetRadius: layout.radius });
          }
        }
      }
      if (spawned.length > 0) {
        applyForgeEvent({ kind: 'tasks_spawned', items: spawned, reducedMotion: reduced });
      }

      // 2. Threads that finished / moved to a card / were cancelled
      const removedIds: string[] = [];
      const currentHeld = new Set(forgeState.heldTaskIds);
      for (const oldId of prevTaskIds) {
        if (currentSet.has(oldId)) continue;
        removedIds.push(oldId);

        if (activeHoveredId === oldId) setHover(null);

        if (justForgedIds[oldId]) {
          const { [oldId]: _stalePop, ...restPop } = justForgedIds;
          justForgedIds = restPop;
        }

        if (currentHeld.has(oldId)) {
          continue;
        }

        if (!reduced) {
          const oldLayout = prevLayoutById.get(oldId);
          const oldIdentity = prevIdentityById.get(oldId);
          if (oldLayout && oldIdentity) {
            const exitKey = `${oldId}-${++exitSeqCounter}`;
            exitingBots = [
              ...exitingBots,
              { key: exitKey, taskId: oldId, identity: oldIdentity, layout: oldLayout }
            ];
            scheduleTimer(() => {
              exitingBots = exitingBots.filter((entry) => entry.key !== exitKey);
            }, EXIT_RETIRE_MS);
          }
        }
      }

      if (removedIds.length > 0) {
        applyForgeEvent({ kind: 'tasks_removed', taskIds: removedIds });
      }

      prevTaskIds = currentSet;
      prevLayoutById = new Map(Object.entries(currentLayouts));
      prevIdentityById = new Map(Object.entries(currentIdentities));
    });
  });

  // Clear pending timers when unmounted.
  $effect(() => {
    return () => {
      for (const id of pendingTimers) clearTimeout(id);
      pendingTimers.clear();
    };
  });
</script>

{#snippet crewSprite(identity: CrewThreadIdentity)}
  {@const def = CREW_BOT_DEFS[identity.botId]}
  <svg viewBox={def.viewBox} shape-rendering="crispEdges" aria-hidden="true">
    {#each def.rects as rect, i (i)}
      <rect
        x={rect.x}
        y={rect.y}
        width={rect.width}
        height={rect.height}
        fill={identity.palette[rect.ink]}
      />
    {/each}
  </svg>
{/snippet}

<section
  class="ambient-trimmed"
  class:active={activeCount > 0}
  class:forging={isForgeActive}
  class:has-hover={activeHoveredId !== null}
  aria-label={stageAriaLabel}
>
  <div class="orbit-stage" style:--rca-stage={`${STAGE_SIZE}px`}>
    <!-- Orbital Rings & Idle Gold Arc -->
    <svg
      class="orbit-rings-svg"
      viewBox={`0 0 ${STAGE_SIZE} ${STAGE_SIZE}`}
      aria-hidden="true"
    >
      <defs>
        <linearGradient id={`${uid}-idle-arc`} x1="0%" y1="0%" x2="100%" y2="0%">
          <stop offset="0%" stop-color="#d49a24" stop-opacity="0" />
          <stop offset="65%" stop-color="#d49a24" stop-opacity="0.34" />
          <stop offset="100%" stop-color="#ead292" stop-opacity="0.58" />
        </linearGradient>
      </defs>

      <circle
        class="orbit-track-inner"
        class:orbit-track-active={activeCount > 0 || isForgeActive}
        cx={STAGE_CENTER}
        cy={STAGE_CENTER}
        r={innerRadius}
        fill="none"
        stroke-width="1"
      />

      {#if useTwoRings}
        <circle
          class="orbit-track-outer"
          cx={STAGE_CENTER}
          cy={STAGE_CENTER}
          r={OUTER_RADIUS_DUAL}
          fill="none"
          stroke-width="1"
          stroke-dasharray="2 4"
        />
      {/if}

      {#if activeCount === 0 && !isForgeVisible}
        <g class="idle-arc" style:transform-origin={`${STAGE_CENTER}px ${STAGE_CENTER}px`}>
          <path
            d={`M ${STAGE_CENTER} ${STAGE_CENTER - INNER_RADIUS_SINGLE} A ${INNER_RADIUS_SINGLE} ${INNER_RADIUS_SINGLE} 0 0 1 ${STAGE_CENTER + 62} ${STAGE_CENTER - 36}`}
            fill="none"
            stroke={`url(#${uid}-idle-arc)`}
            stroke-width="1.35"
            stroke-linecap="round"
          />
        </g>
      {/if}
    </svg>

    <!-- Dispatch Ripple emitted by Roger when a forged robot enters orbit -->
    {#if rippleSeq > 0}
      {#key rippleSeq}
        <div class="dispatch-ripple" aria-hidden="true"></div>
      {/key}
    {/if}

    <!-- Two-Phase Precision Gantry at Roger's 12-o'clock Orbital Launch Zone -->
    {#if isForgeVisible}
      {#key forgeState.gantrySeq}
        {@const phase = forgeState.phase}
        {@const deploying = forgeState.currentDeploy}
        {@const deployLeadMs = forgeState.deployFromIdle ? 140 : 0}
        {@const motionKey =
          phase === 'deploying' ? `deploy-${forgeState.deploySeq}` : `phase-${phase}`}
        <div
          class="forge-rig"
          class:phase-forging={phase === 'forging'}
          class:phase-deploying={phase === 'deploying'}
          class:phase-retracting={phase === 'retracting'}
          class:from-idle={forgeState.deployFromIdle}
          style:--forge-y={`${forgeY}px`}
          style:--bot-accent={forgeAccent}
          style:--deploy-lead={`${deployLeadMs}ms`}
          aria-hidden="true"
        >
          <!-- Overhead Gunmetal Gantry Frame & Vertical Pneumatic Press Head -->
          <svg class="forge-gantry-svg" viewBox="0 0 76 58" fill="none">
            <!-- Persistent structural rails (never remount between Phase 1 and Phase 2) -->
            <path
              class="gantry-frame"
              d="M 14 42 L 14 14 L 22 7 L 54 7 L 62 14 L 62 42"
              stroke-width="1.6"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
            <line class="gantry-brace" x1="18" y1="11" x2="58" y2="11" stroke-width="1" />
            <!-- Industrial status beacon LED -->
            <rect class="gantry-beacon" x="35.5" y="5.5" width="5" height="2.2" rx="1" />

            <!-- Moving Hydraulic Stamp Ram & Assembly Clamps -->
            {#key motionKey}
              <g class="forge-press-ram">
                <rect class="ram-shaft" x="35.5" y="10" width="5" height="8" rx="1" />
                <rect class="ram-head" x="28" y="17" width="20" height="4" rx="1.2" />
                <line class="ram-edge" x1="30" y1="21" x2="46" y2="21" stroke-width="1.1" />
              </g>

              <g class="forge-clamp-left">
                <path
                  class="clamp-jaw"
                  d="M 17 28 L 24 28 L 26 31 L 26 37 L 24 40 L 17 40"
                  stroke-width="1.4"
                  stroke-linejoin="round"
                />
                <rect class="clamp-tip" x="24.5" y="31.5" width="2" height="5" rx="0.6" />
              </g>
              <g class="forge-clamp-right">
                <path
                  class="clamp-jaw"
                  d="M 59 28 L 52 28 L 50 31 L 50 37 L 52 40 L 59 40"
                  stroke-width="1.4"
                  stroke-linejoin="round"
                />
                <rect class="clamp-tip" x="49.5" y="31.5" width="2" height="5" rx="0.6" />
              </g>
            {/key}
          </svg>

          <!-- Phase 1: Continuous Blueprint Fabrication Cradle -->
          {#if phase === 'forging'}
            <div class="forge-cradle forge-cradle-forging">
              <div class="forge-weld-flash forge-weld-loop"></div>

              <svg
                class="forge-sprite forge-wireframe forge-wireframe-loop"
                viewBox={blueprintDef.viewBox}
                shape-rendering="crispEdges"
              >
                {#each blueprintDef.silhouetteRects as rect, i (i)}
                  <rect
                    x={rect.x}
                    y={rect.y}
                    width={rect.width}
                    height={rect.height}
                    fill="rgba(56, 189, 248, 0.14)"
                    stroke="#38bdf8"
                    stroke-width="0.45"
                  />
                {/each}
              </svg>

              <div class="forge-scanline forge-scanline-loop"></div>
            </div>

            <div class="forge-sparks">
              {#each FORGING_LOOP_SPARKS as spark, idx (idx)}
                <span
                  class="weld-spark weld-spark-loop"
                  class:spark-amber={spark.tone === 'amber'}
                  class:spark-cyan={spark.tone === 'cyan'}
                  style:--sx={`${spark.dx}px`}
                  style:--sy={`${spark.dy}px`}
                  style:--srot={`${spark.rot}deg`}
                  style:--sdelay={`${spark.delay}ms`}
                  style:--slen={`${spark.len}px`}
                ></span>
              {/each}
            </div>
          {:else if phase === 'deploying' && deploying}
            <!-- Phase 2: Completion Stamp -> Solid Color Robot Reveal -> Release onto Orbit -->
            {#key forgeState.deploySeq}
              <div class="forge-cradle forge-cradle-deploy">
                <div class="forge-weld-flash forge-weld-stamp"></div>

                <svg
                  class="forge-sprite forge-wireframe forge-wireframe-fade"
                  viewBox={blueprintDef.viewBox}
                  shape-rendering="crispEdges"
                >
                  {#each blueprintDef.silhouetteRects as rect, i (i)}
                    <rect
                      x={rect.x}
                      y={rect.y}
                      width={rect.width}
                      height={rect.height}
                      fill="none"
                      stroke="#38bdf8"
                      stroke-width="0.45"
                    />
                  {/each}
                </svg>

                <div class="forge-solid-reveal">
                  {@render crewSprite(deploying.identity)}
                </div>

                <div class="forge-scanline forge-scanline-stamp"></div>
              </div>

              <div class="forge-sparks">
                {#each DEPLOY_WELD_SPARKS as spark, idx (idx)}
                  <span
                    class="weld-spark weld-spark-burst"
                    class:spark-amber={spark.tone === 'amber'}
                    class:spark-cyan={spark.tone === 'cyan'}
                    class:spark-accent={spark.tone === 'accent'}
                    style:--sx={`${spark.dx}px`}
                    style:--sy={`${spark.dy}px`}
                    style:--srot={`${spark.rot}deg`}
                    style:--sdelay={`${spark.delay + deployLeadMs}ms`}
                    style:--slen={`${spark.len}px`}
                  ></span>
                {/each}
              </div>
            {/key}
          {/if}
        </div>
      {/key}
    {/if}

    <!-- Centerpiece: Authentic 16×16 Roger App Icon Mascot -->
    <div class="roger-hub" class:dispatching={rippleActive} class:forging={isForgeActive}>
      <div class="roger-wrap">
        <svg class="roger-svg" viewBox="0 0 16 16" role="img" aria-label="Roger">
          <defs>
            <clipPath id={`${uid}-roger-visor`}>
              <rect
                x={ROGER_APP_AVATAR_VISOR_CAVITY.x}
                y={ROGER_APP_AVATAR_VISOR_CAVITY.y}
                width={ROGER_APP_AVATAR_VISOR_CAVITY.width}
                height={ROGER_APP_AVATAR_VISOR_CAVITY.height}
              />
            </clipPath>
          </defs>
          <g shape-rendering="crispEdges">
            {#each ROGER_APP_AVATAR_BODY_RECTS as rect, i (i)}
              <rect
                x={rect.x}
                y={rect.y}
                width={rect.width}
                height={rect.height}
                fill={ROGER_APP_AVATAR_PALETTE[rect.ink]}
              />
            {/each}
          </g>
          <g shape-rendering="crispEdges" fill={ROGER_APP_AVATAR_PALETTE.G}>
            {#each ROGER_APP_AVATAR_ANTENNA_TIP_RECTS as tip, i (i)}
              <rect
                class="antenna-tip"
                x={tip.x}
                y={tip.y}
                width={tip.width}
                height={tip.height}
              />
            {/each}
          </g>
          <rect
            shape-rendering="crispEdges"
            x={ROGER_APP_AVATAR_VISOR_CAVITY.x}
            y={ROGER_APP_AVATAR_VISOR_CAVITY.y}
            width={ROGER_APP_AVATAR_VISOR_CAVITY.width}
            height={ROGER_APP_AVATAR_VISOR_CAVITY.height}
            fill={ROGER_APP_AVATAR_PALETTE.V}
          />
          <g clip-path={`url(#${uid}-roger-visor)`}>
            <g class="roger-eye-gaze">
              <g
                class="roger-eye-blink"
                shape-rendering="crispEdges"
                fill={ROGER_APP_AVATAR_PALETTE.G}
              >
                <rect
                  class="roger-visor-bar"
                  x={ROGER_APP_AVATAR_VISOR_BAR.x}
                  y={ROGER_APP_AVATAR_VISOR_BAR.y}
                  width={ROGER_APP_AVATAR_VISOR_BAR.width}
                  height={ROGER_APP_AVATAR_VISOR_BAR.height}
                />
              </g>
            </g>
          </g>
        </svg>
      </div>
    </div>

    <!-- Upright Orbiting Crew Robots -->
    <div class="crew-layer">
      {#each orbitLayouts as slot (slot.id)}
        {@const identity = crewIdentities[slot.id]}
        {@const task = taskById[slot.id]}
        {#if identity && task}
          {@const isHeld = heldTaskIdSet.has(slot.id)}
          {@const isJustForged = Boolean(justForgedIds[slot.id])}
          {@const slotAngle = isHeld ? 0 : slot.startAngle}
          {@const trail = computeTrailArc(slot.radius, slot.clockwise)}
          {@const trailGradId = `${uid}-tr-${slot.id.replace(/[^a-zA-Z0-9_-]/g, '')}`}
          <div
            class="orbit-slot"
            class:ccw={!slot.clockwise}
            class:is-hovered={activeHoveredId === slot.id}
            class:is-forging={isHeld}
            class:just-forged={isJustForged}
            style:--bot-accent={identity.accent}
            style:--orbit-r={`${slot.radius}px`}
            style:--start-angle={`${slotAngle.toFixed(1)}deg`}
            style:--orbit-dur={`${slot.durationSec}s`}
          >
            <div class="orbit-carrier">
              <svg
                class="orbit-trail"
                viewBox={`0 0 ${STAGE_SIZE} ${STAGE_SIZE}`}
                aria-hidden="true"
              >
                <defs>
                  <linearGradient
                    id={trailGradId}
                    x1={trail.x1}
                    y1={trail.y1}
                    x2={trail.x2}
                    y2={trail.y2}
                    gradientUnits="userSpaceOnUse"
                  >
                    <stop offset="0%" stop-color={identity.accent} stop-opacity="0" />
                    <stop offset="100%" stop-color={identity.accent} stop-opacity="0.46" />
                  </linearGradient>
                </defs>
                <path
                  d={trail.path}
                  fill="none"
                  stroke={`url(#${trailGradId})`}
                  stroke-width="1.6"
                  stroke-linecap="round"
                />
              </svg>

              <div class="orbit-arm">
                <div class="bot-counter-slot">
                  <div class="bot-counter-spin">
                    <div class="bot-motion">
                      <button
                        type="button"
                        class="crew-bot"
                        aria-label={`${identity.botName}: ${task.title}`}
                        title={`${identity.botName} — ${task.title} (Shift+Click to attach)`}
                        onmouseenter={() => setHover(slot.id)}
                        onmouseleave={() => {
                          if (activeHoveredId === slot.id) setHover(null);
                        }}
                        onfocus={() => setHover(slot.id)}
                        onblur={() => {
                          if (activeHoveredId === slot.id) setHover(null);
                        }}
                        onmousedown={(e) => {
                          if (e.shiftKey) e.preventDefault();
                        }}
                        onclick={(e) => {
                          if (e.shiftKey && onAttachThread) {
                            e.preventDefault();
                            e.stopPropagation();
                            onAttachThread(slot.id);
                            return;
                          }
                          onOpenThread(slot.id);
                        }}
                      >
                        {@render crewSprite(identity)}
                        <span class="bot-tag" aria-hidden="true">{identity.botName}</span>
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        {/if}
      {/each}

      <!-- Smoothly Retracting Crew Robots for Recently Finished Threads -->
      {#each exitingBots as exited (exited.key)}
        <div
          class="orbit-slot exiting"
          class:ccw={!exited.layout.clockwise}
          style:--bot-accent={exited.identity.accent}
          style:--orbit-r={`${exited.layout.radius}px`}
          style:--start-angle={`${exited.layout.startAngle.toFixed(1)}deg`}
          style:--orbit-dur={`${exited.layout.durationSec}s`}
          aria-hidden="true"
        >
          <div class="orbit-carrier">
            <div class="orbit-arm">
              <div class="bot-counter-slot">
                <div class="bot-counter-spin">
                  <div class="bot-motion">
                    <div class="crew-bot">
                      {@render crewSprite(exited.identity)}
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      {/each}
    </div>
  </div>
</section>

<style>
  .ambient-trimmed {
    --ease-spring: cubic-bezier(0.22, 1.28, 0.36, 1);
    --rca-hub-bg: radial-gradient(circle at 50% 36%, #1d1e25 0%, #131418 100%);
    --rca-hub-border: rgba(255, 255, 255, 0.085);
    --rca-hub-shadow:
      0 10px 28px rgba(0, 0, 0, 0.48),
      inset 0 1px 0 rgba(255, 255, 255, 0.06);
    --rca-track-idle: rgba(255, 255, 255, 0.048);
    --rca-track-active: rgba(255, 255, 255, 0.075);
    --rca-track-outer: rgba(255, 255, 255, 0.05);
    --rca-bot-bg: #151619;
    --rca-badge: 48px;
    /* The art is a 16px grid: only multiples of 16 draw evenly on 1x displays. */
    --rca-sprite: 32px;
    --rca-tag-bg: rgba(16, 17, 21, 0.94);
    --rca-gantry-metal: #7c8496;
    --rca-gantry-dark: #2a2e38;
    --rca-gantry-edge: #c7cedc;

    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    width: 100%;
    max-width: 660px;
    max-height: 100%;
    min-height: 0;
    gap: 16px;
    padding: 22px 16px 12px;
    overflow: hidden;
  }

  :global(:root[data-theme='light']) .ambient-trimmed {
    --rca-hub-bg: radial-gradient(circle at 50% 36%, #22242c 0%, #151619 100%);
    --rca-hub-border: rgba(0, 0, 0, 0.16);
    --rca-hub-shadow:
      0 10px 24px rgba(0, 0, 0, 0.18),
      inset 0 1px 0 rgba(255, 255, 255, 0.1);
    --rca-track-idle: rgba(0, 0, 0, 0.07);
    --rca-track-active: rgba(0, 0, 0, 0.1);
    --rca-track-outer: rgba(0, 0, 0, 0.075);
    --rca-bot-bg: #1b1d22;
    --rca-tag-bg: rgba(23, 24, 28, 0.94);
    --rca-gantry-metal: #525968;
    --rca-gantry-dark: #d7dce6;
    --rca-gantry-edge: #303542;
  }

  /* ── Orbital Centerpiece Stage ── */
  .orbit-stage {
    position: relative;
    width: var(--rca-stage);
    height: var(--rca-stage);
    display: flex;
    align-items: center;
    justify-content: center;
    flex: 0 0 auto;
    user-select: none;
  }

  .orbit-rings-svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    pointer-events: none;
    overflow: visible;
  }

  .orbit-track-inner {
    stroke: var(--rca-track-idle);
    transition: stroke 260ms ease;
  }

  .orbit-track-inner.orbit-track-active {
    stroke: var(--rca-track-active);
  }

  .orbit-track-outer {
    stroke: var(--rca-track-outer);
  }

  .idle-arc {
    animation: rca-spin-cw 16s linear infinite;
  }

  /* Dispatch ripple emitted by Roger when a forged crew robot launches */
  .dispatch-ripple {
    position: absolute;
    width: 78px;
    height: 78px;
    border-radius: 50%;
    border: 1.5px solid rgba(234, 210, 146, 0.72);
    pointer-events: none;
    opacity: 0;
    z-index: 4;
    animation: rca-dispatch-pulse 640ms cubic-bezier(0.16, 0.84, 0.32, 1) forwards;
  }

  @keyframes rca-dispatch-pulse {
    0% {
      transform: scale(0.92);
      opacity: 0.78;
    }
    100% {
      transform: scale(2.15);
      opacity: 0;
    }
  }

  /* ── Two-Phase Precision Gantry (12-o'clock Launch Bay) ── */
  .forge-rig {
    position: absolute;
    left: 50%;
    top: var(--forge-y, 36px);
    width: 76px;
    height: 58px;
    transform: translate(-50%, -34px);
    pointer-events: none;
    z-index: 16;
    transition: top 260ms var(--ease-out);
    animation: rca-gantry-enter 220ms cubic-bezier(0.2, 0.85, 0.25, 1) forwards;
  }

  .forge-rig.phase-retracting {
    animation: rca-gantry-retract 260ms cubic-bezier(0.4, 0, 0.8, 0.6) forwards;
  }

  .forge-gantry-svg {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    overflow: visible;
    /* Gantry art is drawn around a 30px cradle; scale it to the badge about the cradle centre. */
    transform: scale(calc(48 / 30));
    transform-origin: 38px 34px;
  }

  .gantry-frame {
    stroke: var(--rca-gantry-metal);
    opacity: 0.88;
  }

  .gantry-brace {
    stroke: var(--rca-gantry-metal);
    opacity: 0.44;
  }

  .gantry-beacon {
    fill: #fbbf24;
    transition: fill 180ms ease;
  }

  .forge-rig.phase-forging .gantry-beacon {
    animation: rca-beacon-pulse 760ms ease-in-out infinite;
  }

  .forge-rig.phase-deploying .gantry-beacon {
    fill: var(--bot-accent);
    animation: rca-beacon-pulse 210ms ease-in-out 2;
  }

  .forge-rig.phase-retracting .gantry-beacon {
    opacity: 0.35;
  }

  .ram-shaft {
    fill: var(--rca-gantry-dark);
    stroke: var(--rca-gantry-metal);
    stroke-width: 1;
  }

  .ram-head {
    fill: var(--rca-gantry-dark);
    stroke: var(--rca-gantry-edge);
    stroke-width: 1;
  }

  .ram-edge {
    stroke: #ead292;
    opacity: 0.85;
  }

  .clamp-jaw {
    stroke: var(--rca-gantry-edge);
  }

  .clamp-tip {
    fill: #d49a24;
  }

  /* Phase 1: Continuous pneumatic fabrication cycle */
  .forge-rig.phase-forging .forge-press-ram {
    animation: rca-press-forge-loop 1360ms ease-in-out infinite;
  }

  .forge-rig.phase-forging .forge-clamp-left {
    animation: rca-clamp-forge-left 1360ms ease-in-out infinite;
  }

  .forge-rig.phase-forging .forge-clamp-right {
    animation: rca-clamp-forge-right 1360ms ease-in-out infinite;
  }

  /* Phase 2: Crisp completion stamp & clamp release */
  .forge-rig.phase-deploying .forge-press-ram {
    animation: rca-press-deploy-stamp 560ms cubic-bezier(0.22, 0.9, 0.3, 1) var(--deploy-lead, 0ms)
      both;
  }

  .forge-rig.phase-deploying .forge-clamp-left {
    animation: rca-clamp-deploy-left 560ms cubic-bezier(0.2, 0.85, 0.25, 1) var(--deploy-lead, 0ms)
      both;
  }

  .forge-rig.phase-deploying .forge-clamp-right {
    animation: rca-clamp-deploy-right 560ms cubic-bezier(0.2, 0.85, 0.25, 1) var(--deploy-lead, 0ms)
      both;
  }

  .forge-rig.phase-deploying.from-idle .forge-clamp-left {
    animation-name: rca-clamp-idle-deploy-left;
  }

  .forge-rig.phase-deploying.from-idle .forge-clamp-right {
    animation-name: rca-clamp-idle-deploy-right;
  }

  /* Retracting: open jaws & lift ram smoothly */
  .forge-rig.phase-retracting .forge-press-ram {
    transform: translateY(-9px);
    transition: transform 200ms ease-out;
  }

  .forge-rig.phase-retracting .forge-clamp-left {
    transform: translateX(-9px);
    transition: transform 200ms ease-out;
  }

  .forge-rig.phase-retracting .forge-clamp-right {
    transform: translateX(9px);
    transition: transform 200ms ease-out;
  }

  /* Fabrication Cradle centered on (38, 34) -> matches (102, forgeY) on stage */
  .forge-cradle {
    position: absolute;
    left: 50%;
    top: 34px;
    width: var(--rca-badge);
    height: var(--rca-badge);
    transform: translate(-50%, -50%);
    border-radius: 50%;
    border: 1.5px solid color-mix(in srgb, var(--bot-accent) 68%, transparent);
    background: var(--rca-bot-bg);
    box-shadow:
      0 0 14px color-mix(in srgb, var(--bot-accent) 36%, transparent),
      0 4px 10px rgba(0, 0, 0, 0.55);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }

  .forge-cradle-forging {
    border-color: rgba(56, 189, 248, 0.62);
    box-shadow:
      0 0 14px rgba(56, 189, 248, 0.28),
      0 0 8px rgba(212, 154, 36, 0.2),
      0 4px 10px rgba(0, 0, 0, 0.55);
    animation:
      rca-cradle-enter 200ms ease-out forwards,
      rca-cradle-forge-glow 1360ms ease-in-out infinite;
  }

  .forge-cradle-deploy {
    animation: rca-cradle-deploy-life 430ms ease-out var(--deploy-lead, 0ms) both;
  }

  .forge-weld-flash {
    position: absolute;
    inset: -6px;
    border-radius: 50%;
    background: radial-gradient(
      circle at 50% 44%,
      rgba(255, 244, 204, 0.95) 0%,
      rgba(251, 191, 36, 0.65) 30%,
      rgba(56, 189, 248, 0.35) 58%,
      transparent 76%
    );
    opacity: 0;
  }

  .forge-weld-loop {
    animation: rca-weld-forge-loop 1360ms ease-in-out infinite;
  }

  .forge-weld-stamp {
    animation: rca-weld-flash 360ms ease-out calc(var(--deploy-lead, 0ms) + 40ms) both;
  }

  .forge-sprite,
  .forge-solid-reveal {
    position: absolute;
    width: var(--rca-sprite);
    height: var(--rca-sprite);
    display: flex;
    align-items: center;
    justify-content: center;
  }

  .forge-solid-reveal :global(svg) {
    width: var(--rca-sprite);
    height: var(--rca-sprite);
    display: block;
  }

  .forge-wireframe {
    filter: drop-shadow(0 0 3px rgba(56, 189, 248, 0.72));
  }

  .forge-wireframe-loop {
    animation: rca-wireframe-forge-loop 1360ms ease-in-out infinite;
  }

  .forge-wireframe-fade {
    opacity: 0.9;
    animation: rca-wireframe-deploy-fade 300ms ease-out var(--deploy-lead, 0ms) both;
  }

  .forge-solid-reveal {
    clip-path: inset(0 0 100% 0);
    animation: rca-solid-scan 320ms cubic-bezier(0.25, 0.85, 0.35, 1)
      calc(var(--deploy-lead, 0ms) + 50ms) both;
  }

  .forge-scanline {
    position: absolute;
    left: 6px;
    right: 6px;
    top: 8px;
    height: 2px;
    border-radius: 2px;
    background: linear-gradient(
      90deg,
      transparent,
      #ead292 25%,
      #38bdf8 55%,
      #ead292 80%,
      transparent
    );
    box-shadow:
      0 0 6px #38bdf8,
      0 0 8px rgba(251, 191, 36, 0.75);
    opacity: 0;
  }

  .forge-scanline-loop {
    animation: rca-scanline-forge-loop 1360ms ease-in-out infinite;
  }

  .forge-scanline-stamp {
    animation: rca-scanline-sweep 320ms cubic-bezier(0.25, 0.85, 0.35, 1)
      calc(var(--deploy-lead, 0ms) + 50ms) both;
  }

  .forge-sparks {
    position: absolute;
    left: 50%;
    top: 34px;
    width: 0;
    height: 0;
  }

  .weld-spark {
    position: absolute;
    left: 0;
    top: 0;
    width: var(--slen, 6px);
    height: 1.8px;
    border-radius: 999px;
    opacity: 0;
    transform-origin: left center;
    will-change: transform, opacity;
  }

  .weld-spark-loop {
    animation: rca-spark-forge-loop 1360ms cubic-bezier(0.14, 0.82, 0.28, 1) var(--sdelay, 0ms)
      infinite;
  }

  .weld-spark-burst {
    animation: rca-spark-burst 420ms cubic-bezier(0.14, 0.82, 0.28, 1) var(--sdelay, 60ms) both;
  }

  .weld-spark.spark-amber {
    background: linear-gradient(90deg, rgba(251, 191, 36, 0.2), #fde68a);
    box-shadow: 0 0 5px rgba(251, 191, 36, 0.85);
  }

  .weld-spark.spark-cyan {
    background: linear-gradient(90deg, rgba(34, 211, 238, 0.2), #a5f3fc);
    box-shadow: 0 0 5px rgba(34, 211, 238, 0.85);
  }

  .weld-spark.spark-accent {
    background: linear-gradient(
      90deg,
      color-mix(in srgb, var(--bot-accent) 25%, transparent),
      var(--bot-accent)
    );
    box-shadow: 0 0 5px color-mix(in srgb, var(--bot-accent) 85%, transparent);
  }

  /* ── Gantry Lifecycle Keyframes ── */
  @keyframes rca-gantry-enter {
    0% {
      opacity: 0;
      transform: translate(-50%, -41px) scale(0.94);
    }
    100% {
      opacity: 1;
      transform: translate(-50%, -34px) scale(1);
    }
  }

  @keyframes rca-gantry-retract {
    0% {
      opacity: 1;
      transform: translate(-50%, -34px) scale(1);
    }
    100% {
      opacity: 0;
      transform: translate(-50%, -42px) scale(0.94);
    }
  }

  @keyframes rca-beacon-pulse {
    0%,
    100% {
      opacity: 0.38;
    }
    50% {
      opacity: 1;
    }
  }

  /* Phase 1 Continuous Forging Keyframes */
  @keyframes rca-press-forge-loop {
    0%,
    100% {
      transform: translateY(-6.5px);
    }
    18% {
      transform: translateY(-0.5px);
    }
    28% {
      transform: translateY(-2px);
    }
    48% {
      transform: translateY(-5.5px);
    }
    64% {
      transform: translateY(0px);
    }
    74% {
      transform: translateY(-1.5px);
    }
  }

  @keyframes rca-clamp-forge-left {
    0%,
    100% {
      transform: translateX(-1px);
    }
    20%,
    68% {
      transform: translateX(0.4px);
    }
    46% {
      transform: translateX(-1.4px);
    }
  }

  @keyframes rca-clamp-forge-right {
    0%,
    100% {
      transform: translateX(1px);
    }
    20%,
    68% {
      transform: translateX(-0.4px);
    }
    46% {
      transform: translateX(1.4px);
    }
  }

  @keyframes rca-cradle-enter {
    0% {
      opacity: 0;
      transform: translate(-50%, -50%) scale(0.76);
    }
    100% {
      opacity: 1;
      transform: translate(-50%, -50%) scale(1);
    }
  }

  @keyframes rca-cradle-forge-glow {
    0%,
    100% {
      border-color: rgba(56, 189, 248, 0.58);
      box-shadow:
        0 0 12px rgba(56, 189, 248, 0.28),
        0 4px 10px rgba(0, 0, 0, 0.55);
    }
    50% {
      border-color: rgba(234, 210, 146, 0.72);
      box-shadow:
        0 0 15px rgba(251, 191, 36, 0.34),
        0 0 10px rgba(56, 189, 248, 0.24),
        0 4px 10px rgba(0, 0, 0, 0.55);
    }
  }

  @keyframes rca-weld-forge-loop {
    0%,
    10%,
    36%,
    56%,
    84%,
    100% {
      opacity: 0;
      transform: scale(0.5);
    }
    19%,
    65% {
      opacity: 0.62;
      transform: scale(1.02);
    }
  }

  @keyframes rca-wireframe-forge-loop {
    0%,
    100% {
      opacity: 0.68;
      transform: scale(0.97);
    }
    22%,
    68% {
      opacity: 1;
      transform: scale(1.02);
    }
    50% {
      opacity: 0.8;
      transform: scale(0.99);
    }
  }

  @keyframes rca-scanline-forge-loop {
    0% {
      opacity: 0.15;
      transform: translateY(0px);
    }
    12% {
      opacity: 0.95;
    }
    46% {
      opacity: 0.95;
      transform: translateY(var(--rca-sprite));
    }
    54% {
      opacity: 0.95;
      transform: translateY(var(--rca-sprite));
    }
    88% {
      opacity: 0.95;
      transform: translateY(0px);
    }
    100% {
      opacity: 0.15;
      transform: translateY(0px);
    }
  }

  @keyframes rca-spark-forge-loop {
    0%,
    66%,
    100% {
      opacity: 0;
      transform: translate(0, 0) rotate(var(--srot)) scaleX(0.35);
    }
    8% {
      opacity: 0.95;
      transform: translate(calc(var(--sx) * 0.26), calc(var(--sy) * 0.26)) rotate(var(--srot))
        scaleX(1.05);
    }
    34% {
      opacity: 0;
      transform: translate(var(--sx), var(--sy)) rotate(var(--srot)) scaleX(0.25);
    }
  }

  /* Phase 2 Completion Stamp & Release Keyframes */
  @keyframes rca-press-deploy-stamp {
    0% {
      transform: translateY(-6px);
    }
    16% {
      transform: translateY(1.5px);
    }
    30% {
      transform: translateY(0px);
    }
    58% {
      transform: translateY(0px);
    }
    86%,
    100% {
      transform: translateY(-9px);
    }
  }

  @keyframes rca-clamp-deploy-left {
    0% {
      transform: translateX(0px);
    }
    56% {
      transform: translateX(0px);
    }
    88%,
    100% {
      transform: translateX(-9px);
    }
  }

  @keyframes rca-clamp-deploy-right {
    0% {
      transform: translateX(0px);
    }
    56% {
      transform: translateX(0px);
    }
    88%,
    100% {
      transform: translateX(9px);
    }
  }

  @keyframes rca-clamp-idle-deploy-left {
    0% {
      transform: translateX(-8px);
    }
    16% {
      transform: translateX(0px);
    }
    58% {
      transform: translateX(0px);
    }
    88%,
    100% {
      transform: translateX(-9px);
    }
  }

  @keyframes rca-clamp-idle-deploy-right {
    0% {
      transform: translateX(8px);
    }
    16% {
      transform: translateX(0px);
    }
    58% {
      transform: translateX(0px);
    }
    88%,
    100% {
      transform: translateX(9px);
    }
  }

  @keyframes rca-cradle-deploy-life {
    0% {
      opacity: 1;
      transform: translate(-50%, -50%) scale(1);
    }
    86% {
      opacity: 1;
      transform: translate(-50%, -50%) scale(1.03);
    }
    100% {
      opacity: 0;
      transform: translate(-50%, -50%) scale(1.06);
    }
  }

  @keyframes rca-weld-flash {
    0% {
      opacity: 0;
      transform: scale(0.45);
    }
    24% {
      opacity: 0.98;
      transform: scale(1.12);
    }
    100% {
      opacity: 0;
      transform: scale(1.38);
    }
  }

  @keyframes rca-wireframe-deploy-fade {
    0% {
      opacity: 0.92;
    }
    60% {
      opacity: 0.45;
    }
    100% {
      opacity: 0;
    }
  }

  @keyframes rca-solid-scan {
    0% {
      clip-path: inset(0 0 100% 0);
    }
    100% {
      clip-path: inset(0 0 0% 0);
    }
  }

  @keyframes rca-scanline-sweep {
    0% {
      opacity: 0;
      transform: translateY(0px);
    }
    12% {
      opacity: 1;
    }
    88% {
      opacity: 1;
    }
    100% {
      opacity: 0;
      transform: translateY(var(--rca-sprite));
    }
  }

  @keyframes rca-spark-burst {
    0% {
      opacity: 0;
      transform: translate(0, 0) rotate(var(--srot)) scaleX(0.4);
    }
    16% {
      opacity: 1;
      transform: translate(calc(var(--sx) * 0.25), calc(var(--sy) * 0.25)) rotate(var(--srot))
        scaleX(1.1);
    }
    100% {
      opacity: 0;
      transform: translate(var(--sx), var(--sy)) rotate(var(--srot)) scaleX(0.25);
    }
  }

  /* ── Center Roger Medallion ── */
  .roger-hub {
    position: relative;
    width: 80px;
    height: 80px;
    border-radius: 50%;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--rca-hub-bg);
    border: 1px solid var(--rca-hub-border);
    box-shadow: var(--rca-hub-shadow);
    z-index: 8;
    transition:
      border-color 280ms ease,
      box-shadow 280ms ease,
      background 280ms ease;
  }

  .ambient-trimmed.active .roger-hub {
    border-color: rgba(212, 154, 36, 0.3);
    box-shadow:
      0 0 30px rgba(94, 106, 210, 0.14),
      0 0 16px rgba(212, 154, 36, 0.08),
      var(--rca-hub-shadow);
  }

  .ambient-trimmed.forging .roger-hub {
    border-color: rgba(234, 210, 146, 0.42);
    box-shadow:
      0 0 24px rgba(212, 154, 36, 0.16),
      0 0 18px rgba(56, 189, 248, 0.12),
      var(--rca-hub-shadow);
  }

  .roger-wrap {
    width: 48px;
    height: 48px;
    display: flex;
    align-items: center;
    justify-content: center;
    animation: rca-roger-breathe 4.4s ease-in-out infinite;
    will-change: transform;
  }

  .ambient-trimmed.active .roger-wrap,
  .ambient-trimmed.forging .roger-wrap {
    animation-duration: 3.1s;
  }

  .roger-svg {
    width: 100%;
    height: 100%;
    display: block;
    overflow: visible;
  }

  .roger-eye-blink {
    transform-box: fill-box;
    transform-origin: center center;
    animation: rca-natural-blink 4.7s ease-in-out infinite;
    will-change: transform;
  }

  .roger-eye-gaze {
    animation: rca-roger-glance 7.2s ease-in-out infinite;
    transition: transform 240ms var(--ease-out);
    will-change: transform;
  }

  /* Subtle upward focus toward the 12-o'clock forge gantry while building */
  .roger-hub.forging .roger-eye-gaze {
    animation: none;
    transform: translate(0, -0.45px);
  }

  .roger-hub.forging .antenna-tip,
  .roger-hub.forging .roger-visor-bar,
  .roger-hub.dispatching .antenna-tip,
  .roger-hub.dispatching .roger-visor-bar {
    filter: drop-shadow(0 0 2px #ead292);
  }

  /* ── Orbiting Crew Robot Layer ── */
  .crew-layer {
    position: absolute;
    inset: 0;
    pointer-events: none;
    z-index: 10;
  }

  .orbit-slot {
    position: absolute;
    left: 50%;
    top: 50%;
    width: 0;
    height: 0;
    transform: rotate(var(--start-angle, 0deg));
    transition:
      transform 500ms var(--ease-out),
      opacity 240ms ease;
  }

  .orbit-carrier {
    position: absolute;
    left: 0;
    top: 0;
    width: 0;
    height: 0;
    animation: rca-spin-cw var(--orbit-dur, 12.5s) linear infinite;
    will-change: transform;
  }

  .orbit-slot.ccw .orbit-carrier {
    animation-name: rca-spin-ccw;
  }

  /* Trail SVG rotating along the orbit right behind the crew robot */
  .orbit-trail {
    position: absolute;
    left: calc(var(--rca-stage) / -2);
    top: calc(var(--rca-stage) / -2);
    width: var(--rca-stage);
    height: var(--rca-stage);
    pointer-events: none;
    overflow: visible;
    transition: opacity 280ms ease;
  }

  .orbit-slot.is-forging .orbit-trail {
    opacity: 0;
  }

  .orbit-arm {
    position: absolute;
    left: 0;
    top: 0;
    transform: translateY(calc(var(--orbit-r, 66px) * -1));
    transition: transform 440ms var(--ease-spring);
    will-change: transform, opacity;
  }

  .orbit-slot.exiting .orbit-arm {
    animation: rca-arm-retire-in 280ms var(--ease-out) forwards;
  }

  /* Counter-rotates to cancel both the static slot angle and the live orbit spin.
     The pivot must be the arm point (the badge centre), else the badge drifts off its ring. */
  .bot-counter-slot,
  .bot-counter-spin {
    transform-origin: 0 0;
  }

  .bot-counter-slot {
    transform: rotate(calc(var(--start-angle, 0deg) * -1));
    transition: transform 500ms var(--ease-out);
  }

  .bot-counter-spin {
    animation: rca-spin-ccw var(--orbit-dur, 12.5s) linear infinite;
    will-change: transform;
  }

  .orbit-slot.ccw .bot-counter-spin {
    animation-name: rca-spin-cw;
  }

  .orbit-slot.is-forging .orbit-carrier,
  .orbit-slot.is-forging .bot-counter-spin {
    animation: none;
  }

  .bot-motion {
    display: flex;
    align-items: center;
    justify-content: center;
    transform: translate(-50%, -50%);
  }

  @keyframes rca-arm-retire-in {
    0% {
      transform: translateY(calc(var(--orbit-r, 66px) * -1)) scale(1);
      opacity: 1;
    }
    100% {
      transform: translateY(0px) scale(0.16);
      opacity: 0;
    }
  }

  /* Crew Robot Interactive Badge */
  .crew-bot {
    position: relative;
    pointer-events: auto;
    width: var(--rca-badge);
    height: var(--rca-badge);
    padding: 0;
    border-radius: 50%;
    border: 1.5px solid color-mix(in srgb, var(--bot-accent) 72%, transparent);
    background: var(--rca-bot-bg);
    box-shadow:
      0 0 12px color-mix(in srgb, var(--bot-accent) 30%, transparent),
      0 4px 10px rgba(0, 0, 0, 0.52);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition:
      width 180ms var(--ease-spring),
      height 180ms var(--ease-spring),
      transform 180ms var(--ease-spring),
      box-shadow 180ms ease,
      border-color 180ms ease,
      opacity 120ms ease;
  }

  .orbit-slot.is-forging .crew-bot {
    opacity: 0;
    pointer-events: none;
  }

  .orbit-slot.just-forged .crew-bot {
    animation: rca-forge-release-pop 420ms var(--ease-spring);
  }

  @keyframes rca-forge-release-pop {
    0% {
      transform: scale(0.92);
      box-shadow:
        0 0 20px rgba(251, 191, 36, 0.72),
        0 0 14px color-mix(in srgb, var(--bot-accent) 65%, transparent);
    }
    45% {
      transform: scale(1.18);
    }
    100% {
      transform: scale(1);
    }
  }

  .crew-bot :global(svg) {
    width: var(--rca-sprite);
    height: var(--rca-sprite);
    display: block;
  }

  .crew-bot:focus-visible {
    outline: 2px solid var(--focus-ring);
    outline-offset: 1px;
  }

  /* Tiny name pill shown on hover/focus */
  .bot-tag {
    position: absolute;
    bottom: calc(100% + 5px);
    left: 50%;
    transform: translateX(-50%) translateY(3px);
    padding: 2px 6px;
    border-radius: 999px;
    background: var(--rca-tag-bg);
    border: 1px solid color-mix(in srgb, var(--bot-accent) 55%, rgba(255, 255, 255, 0.12));
    color: #f7f8f8;
    font-size: 9.5px;
    font-weight: 600;
    letter-spacing: 0.01em;
    white-space: nowrap;
    opacity: 0;
    pointer-events: none;
    transition:
      opacity 140ms ease,
      transform 140ms var(--ease-out);
  }

  /* Bidirectional Hover Highlighting */
  .ambient-trimmed.has-hover .orbit-slot:not(.is-hovered) {
    opacity: 0.24;
  }

  .orbit-slot.is-hovered {
    z-index: 20;
  }

  .orbit-slot.is-hovered .crew-bot {
    width: calc(var(--rca-badge) + 6px);
    height: calc(var(--rca-badge) + 6px);
    border-color: var(--bot-accent);
    box-shadow:
      0 0 18px color-mix(in srgb, var(--bot-accent) 55%, transparent),
      0 6px 16px rgba(0, 0, 0, 0.58);
  }

  .orbit-slot.is-hovered .bot-tag {
    opacity: 1;
    transform: translateX(-50%) translateY(0);
  }

  /* ── Shared Motion Keyframes ── */
  @keyframes rca-roger-breathe {
    0%,
    100% {
      transform: scale(1);
    }
    50% {
      transform: scale(1.038);
    }
  }

  @keyframes rca-natural-blink {
    0%,
    92%,
    100% {
      transform: scaleY(1);
    }
    95.5% {
      transform: scaleY(0.12);
    }
    98.5% {
      transform: scaleY(1);
    }
  }

  @keyframes rca-roger-glance {
    0%,
    64%,
    100% {
      transform: translate(0, 0);
    }
    72%,
    80% {
      transform: translate(-0.55px, 0.2px);
    }
    88%,
    94% {
      transform: translate(0.55px, 0.2px);
    }
  }

  @keyframes rca-spin-cw {
    from {
      transform: rotate(0deg);
    }
    to {
      transform: rotate(360deg);
    }
  }

  @keyframes rca-spin-ccw {
    from {
      transform: rotate(360deg);
    }
    to {
      transform: rotate(0deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .idle-arc,
    .dispatch-ripple,
    .forge-rig,
    .gantry-beacon,
    .forge-press-ram,
    .forge-clamp-left,
    .forge-clamp-right,
    .forge-cradle,
    .forge-weld-flash,
    .forge-wireframe,
    .forge-solid-reveal,
    .forge-scanline,
    .weld-spark,
    .roger-wrap,
    .roger-eye-blink,
    .roger-eye-gaze,
    .orbit-carrier,
    .bot-counter-spin,
    .orbit-arm,
    .crew-bot {
      animation: none;
    }
    .forge-wireframe-loop {
      opacity: 0.85;
    }
    .forge-scanline-loop,
    .weld-spark-loop,
    .forge-weld-loop {
      opacity: 0;
    }
    .orbit-slot,
    .orbit-arm,
    .bot-counter-slot,
    .crew-bot,
    .bot-tag,
    .roger-hub,
    .orbit-track-inner,
    .orbit-trail,
    .forge-rig {
      transition-duration: 0.01ms;
    }
  }
</style>
