import type { CrewThreadIdentity } from './orchestratorCrew';

export type ForgePhase = 'idle' | 'forging' | 'deploying' | 'retracting';

export interface ForgeDeployItem {
  readonly taskId: string;
  readonly identity: CrewThreadIdentity;
  readonly targetRadius: number;
}

export interface ForgeMachineState {
  /** Current visual phase of the Precision Gantry. */
  readonly phase: ForgePhase;
  /**
   * Monotonic session sequence incremented only when rising from `idle`.
   * Keeping `gantrySeq` stable across `forging -> deploying -> retracting` keeps the gantry
   * mounted continuously with zero remount flicker or double-entry animation.
   */
  readonly gantrySeq: number;
  /** Monotonic sequence incremented per deployed robot so each stamp/flash/spark burst plays cleanly. */
  readonly deploySeq: number;
  /** Robot currently being stamped & released onto orbit when `phase === 'deploying'`. */
  readonly currentDeploy: ForgeDeployItem | null;
  /** True when the current deployment opened straight from `idle` (not already deployed via forging/queue). */
  readonly deployFromIdle: boolean;
  /** FIFO queue of additional newly spawned robots waiting to deploy out of the gantry. */
  readonly deployQueue: readonly ForgeDeployItem[];
  /** Task IDs held inside the forge / queue (hidden on the orbital ring until released). */
  readonly heldTaskIds: readonly string[];
  /**
   * True once at least one thread has spawned during the current forging wave.
   * Prevents the gantry from looping back into a phantom Phase 1 forge while the Orchestrator LLM
   * merely finishes streaming its closing confirmation message.
   */
  readonly spawnedInCurrentWave: boolean;
  /** Latest reactive `forging` input boolean. */
  readonly isForgingInput: boolean;
}

export type ForgeEvent =
  | { readonly kind: 'set_forging'; readonly forging: boolean; readonly reducedMotion?: boolean }
  | { readonly kind: 'dispatch_started'; readonly reducedMotion?: boolean }
  | {
      readonly kind: 'tasks_spawned';
      readonly items: readonly ForgeDeployItem[];
      readonly reducedMotion?: boolean;
    }
  | { readonly kind: 'tasks_removed'; readonly taskIds: readonly string[] }
  | { readonly kind: 'deploy_released'; readonly deploySeq: number; readonly taskId: string }
  | { readonly kind: 'deploy_finished'; readonly deploySeq: number }
  | { readonly kind: 'retract_finished'; readonly gantrySeq: number };

export type ForgeEffect =
  | {
      readonly kind: 'schedule_deploy';
      readonly deploySeq: number;
      readonly taskId: string;
      readonly fromIdle: boolean;
    }
  | { readonly kind: 'schedule_retract'; readonly gantrySeq: number }
  | { readonly kind: 'emit_release_pop'; readonly taskId: string };

export interface ForgeTransitionResult {
  readonly state: ForgeMachineState;
  readonly effects: readonly ForgeEffect[];
}

/** Phase 2 timing when transitioning seamlessly from an already-engaged gantry (forging or queue). */
export const FORGE_DEPLOY_RELEASE_MS = 400;
export const FORGE_DEPLOY_STAGE_MS = 580;

/** Phase 2 timing when a thread spawns directly from `idle` (includes gantry entry). */
export const FORGE_IDLE_DEPLOY_RELEASE_MS = 540;
export const FORGE_IDLE_DEPLOY_STAGE_MS = 720;

/** Smooth gantry retraction duration (after final deploy or on no-spawn cancel/finish). */
export const FORGE_RETRACT_MS = 260;

export const INITIAL_FORGE_STATE: ForgeMachineState = {
  phase: 'idle',
  gantrySeq: 0,
  deploySeq: 0,
  currentDeploy: null,
  deployFromIdle: false,
  deployQueue: [],
  heldTaskIds: [],
  spawnedInCurrentWave: false,
  isForgingInput: false
};

export function getDeployTimings(fromIdle: boolean): { releaseMs: number; stageMs: number } {
  return fromIdle
    ? { releaseMs: FORGE_IDLE_DEPLOY_RELEASE_MS, stageMs: FORGE_IDLE_DEPLOY_STAGE_MS }
    : { releaseMs: FORGE_DEPLOY_RELEASE_MS, stageMs: FORGE_DEPLOY_STAGE_MS };
}

function enterForgingWave(state: ForgeMachineState): ForgeTransitionResult {
  if (state.phase === 'idle') {
    return {
      state: {
        ...state,
        phase: 'forging',
        gantrySeq: state.gantrySeq + 1,
        currentDeploy: null,
        deployFromIdle: false,
        spawnedInCurrentWave: false,
        isForgingInput: true
      },
      effects: []
    };
  }
  if (state.phase === 'retracting') {
    return {
      state: {
        ...state,
        phase: 'forging',
        currentDeploy: null,
        deployFromIdle: false,
        spawnedInCurrentWave: false,
        isForgingInput: true
      },
      effects: []
    };
  }
  return {
    state: {
      ...state,
      spawnedInCurrentWave: false,
      isForgingInput: true
    },
    effects: []
  };
}

/**
 * Pure state-transition reducer for the two-phase Precision Gantry factory lifecycle:
 * - Phase 1 (`forging`): continuous active fabrication loop while dispatching a prompt.
 * - Phase 2 (`deploying`): crisp completion stamp + solid robot reveal + release onto orbit.
 * - `retracting` -> `idle`: smooth retraction after final release or when dispatching ends without spawning.
 */
export function reduceForgeState(
  state: ForgeMachineState,
  event: ForgeEvent
): ForgeTransitionResult {
  switch (event.kind) {
    case 'set_forging': {
      if (event.forging === state.isForgingInput) {
        return { state, effects: [] };
      }

      if (event.forging) {
        return enterForgingWave(state);
      }

      // Forging stopped (`true -> false`).
      if (state.phase === 'forging') {
        if (event.reducedMotion) {
          return {
            state: {
              ...state,
              phase: 'idle',
              currentDeploy: null,
              deployFromIdle: false,
              spawnedInCurrentWave: false,
              isForgingInput: false
            },
            effects: []
          };
        }
        return {
          state: {
            ...state,
            phase: 'retracting',
            currentDeploy: null,
            deployFromIdle: false,
            spawnedInCurrentWave: false,
            isForgingInput: false
          },
          effects: [{ kind: 'schedule_retract', gantrySeq: state.gantrySeq }]
        };
      }

      return {
        state: {
          ...state,
          spawnedInCurrentWave: false,
          isForgingInput: false
        },
        effects: []
      };
    }

    case 'dispatch_started': {
      return enterForgingWave(state);
    }

    case 'tasks_spawned': {
      if (event.items.length === 0) {
        return { state, effects: [] };
      }

      const knownIds = new Set<string>(state.heldTaskIds);
      if (state.currentDeploy) knownIds.add(state.currentDeploy.taskId);
      for (const queued of state.deployQueue) knownIds.add(queued.taskId);

      const freshItems: ForgeDeployItem[] = [];
      for (const item of event.items) {
        if (knownIds.has(item.taskId)) continue;
        knownIds.add(item.taskId);
        freshItems.push(item);
      }
      if (freshItems.length === 0) {
        return { state, effects: [] };
      }

      const nextSpawnedInWave = state.isForgingInput ? true : state.spawnedInCurrentWave;

      if (event.reducedMotion) {
        return {
          state: {
            ...state,
            phase: state.phase === 'forging' || state.phase === 'retracting' ? 'idle' : state.phase,
            currentDeploy: null,
            deployFromIdle: false,
            deployQueue: [],
            heldTaskIds: [],
            spawnedInCurrentWave: nextSpawnedInWave
          },
          effects: []
        };
      }

      const nextHeld = [...state.heldTaskIds, ...freshItems.map((i) => i.taskId)];

      if (state.phase === 'deploying') {
        return {
          state: {
            ...state,
            deployQueue: [...state.deployQueue, ...freshItems],
            heldTaskIds: nextHeld,
            spawnedInCurrentWave: nextSpawnedInWave
          },
          effects: []
        };
      }

      const [first, ...rest] = freshItems;
      const fromIdle = state.phase === 'idle';
      const nextGantrySeq = fromIdle ? state.gantrySeq + 1 : state.gantrySeq;
      const nextDeploySeq = state.deploySeq + 1;

      return {
        state: {
          ...state,
          phase: 'deploying',
          gantrySeq: nextGantrySeq,
          deploySeq: nextDeploySeq,
          currentDeploy: first,
          deployFromIdle: fromIdle,
          deployQueue: [...state.deployQueue, ...rest],
          heldTaskIds: nextHeld,
          spawnedInCurrentWave: nextSpawnedInWave
        },
        effects: [
          {
            kind: 'schedule_deploy',
            deploySeq: nextDeploySeq,
            taskId: first.taskId,
            fromIdle
          }
        ]
      };
    }

    case 'deploy_released': {
      if (
        state.phase !== 'deploying' ||
        state.deploySeq !== event.deploySeq ||
        state.currentDeploy?.taskId !== event.taskId
      ) {
        return { state, effects: [] };
      }
      if (!state.heldTaskIds.includes(event.taskId)) {
        return { state, effects: [] };
      }
      return {
        state: {
          ...state,
          heldTaskIds: state.heldTaskIds.filter((id) => id !== event.taskId)
        },
        effects: [{ kind: 'emit_release_pop', taskId: event.taskId }]
      };
    }

    case 'deploy_finished': {
      if (state.phase !== 'deploying' || state.deploySeq !== event.deploySeq) {
        return { state, effects: [] };
      }

      const currentId = state.currentDeploy?.taskId ?? null;
      const nextHeld = currentId
        ? state.heldTaskIds.filter((id) => id !== currentId)
        : state.heldTaskIds;

      if (state.deployQueue.length > 0) {
        const [nextItem, ...restQueue] = state.deployQueue;
        const nextDeploySeq = state.deploySeq + 1;
        return {
          state: {
            ...state,
            phase: 'deploying',
            deploySeq: nextDeploySeq,
            currentDeploy: nextItem,
            deployFromIdle: false,
            deployQueue: restQueue,
            heldTaskIds: nextHeld
          },
          effects: [
            {
              kind: 'schedule_deploy',
              deploySeq: nextDeploySeq,
              taskId: nextItem.taskId,
              fromIdle: false
            }
          ]
        };
      }

      if (state.isForgingInput && !state.spawnedInCurrentWave) {
        return {
          state: {
            ...state,
            phase: 'forging',
            currentDeploy: null,
            deployFromIdle: false,
            heldTaskIds: nextHeld
          },
          effects: []
        };
      }

      return {
        state: {
          ...state,
          phase: 'retracting',
          currentDeploy: null,
          deployFromIdle: false,
          heldTaskIds: nextHeld
        },
        effects: [{ kind: 'schedule_retract', gantrySeq: state.gantrySeq }]
      };
    }

    case 'retract_finished': {
      if (state.phase !== 'retracting' || state.gantrySeq !== event.gantrySeq) {
        return { state, effects: [] };
      }
      return {
        state: {
          ...state,
          phase: 'idle',
          currentDeploy: null,
          deployFromIdle: false
        },
        effects: []
      };
    }

    case 'tasks_removed': {
      if (event.taskIds.length === 0) {
        return { state, effects: [] };
      }
      const removed = new Set(event.taskIds);
      const nextHeld = state.heldTaskIds.filter((id) => !removed.has(id));
      const nextQueue = state.deployQueue.filter((item) => !removed.has(item.taskId));
      const activeRemoved = Boolean(
        state.phase === 'deploying' &&
          state.currentDeploy &&
          removed.has(state.currentDeploy.taskId)
      );

      if (!activeRemoved) {
        if (nextHeld.length === state.heldTaskIds.length && nextQueue.length === state.deployQueue.length) {
          return { state, effects: [] };
        }
        return {
          state: {
            ...state,
            heldTaskIds: nextHeld,
            deployQueue: nextQueue
          },
          effects: []
        };
      }

      if (nextQueue.length > 0) {
        const [nextItem, ...restQueue] = nextQueue;
        const nextDeploySeq = state.deploySeq + 1;
        return {
          state: {
            ...state,
            phase: 'deploying',
            deploySeq: nextDeploySeq,
            currentDeploy: nextItem,
            deployFromIdle: false,
            deployQueue: restQueue,
            heldTaskIds: nextHeld
          },
          effects: [
            {
              kind: 'schedule_deploy',
              deploySeq: nextDeploySeq,
              taskId: nextItem.taskId,
              fromIdle: false
            }
          ]
        };
      }

      if (state.isForgingInput && !state.spawnedInCurrentWave) {
        return {
          state: {
            ...state,
            phase: 'forging',
            currentDeploy: null,
            deployFromIdle: false,
            deployQueue: nextQueue,
            heldTaskIds: nextHeld
          },
          effects: []
        };
      }

      return {
        state: {
          ...state,
          phase: 'retracting',
          currentDeploy: null,
          deployFromIdle: false,
          deployQueue: nextQueue,
          heldTaskIds: nextHeld
        },
        effects: [{ kind: 'schedule_retract', gantrySeq: state.gantrySeq }]
      };
    }
  }
}
