import { describe, expect, test } from 'bun:test';
import {
  INNER_RADIUS_SINGLE,
  OUTER_RADIUS_DUAL,
  resolveCrewIdentities
} from '../src/lib/orchestratorCrew';
import {
  FORGE_DEPLOY_RELEASE_MS,
  FORGE_DEPLOY_STAGE_MS,
  FORGE_IDLE_DEPLOY_RELEASE_MS,
  FORGE_IDLE_DEPLOY_STAGE_MS,
  INITIAL_FORGE_STATE,
  getDeployTimings,
  reduceForgeState,
  type ForgeDeployItem
} from '../src/lib/orchestratorForge';

function makeItem(taskId: string, radius = INNER_RADIUS_SINGLE): ForgeDeployItem {
  const identities = resolveCrewIdentities([taskId]);
  return {
    taskId,
    identity: identities[taskId],
    targetRadius: radius
  };
}

describe('orchestratorForge state machine', () => {
  test('Phase 1 -> Phase 2 -> orbiting -> retracting -> idle keeps gantrySeq steady (no double animation)', () => {
    // 1. User submits prompt: immediately enters Phase 1 continuous forging
    const r1 = reduceForgeState(INITIAL_FORGE_STATE, { kind: 'set_forging', forging: true });
    expect(r1.state.phase).toBe('forging');
    expect(r1.state.gantrySeq).toBe(1);
    expect(r1.state.heldTaskIds).toEqual([]);
    expect(r1.effects).toEqual([]);

    // 2. Real thread spawns: transitions directly from forging -> deploying without incrementing gantrySeq
    const item = makeItem('task-1');
    const r2 = reduceForgeState(r1.state, { kind: 'tasks_spawned', items: [item] });
    expect(r2.state.phase).toBe('deploying');
    expect(r2.state.gantrySeq).toBe(1);
    expect(r2.state.deploySeq).toBe(1);
    expect(r2.state.deployFromIdle).toBe(false);
    expect(r2.state.currentDeploy?.taskId).toBe('task-1');
    expect(r2.state.heldTaskIds).toEqual(['task-1']);
    expect(r2.state.spawnedInCurrentWave).toBe(true);
    expect(r2.effects).toEqual([
      { kind: 'schedule_deploy', deploySeq: 1, taskId: 'task-1', fromIdle: false }
    ]);

    // 3. Release moment: robot exits heldTaskIds onto orbit and emits release pop
    const r3 = reduceForgeState(r2.state, {
      kind: 'deploy_released',
      deploySeq: 1,
      taskId: 'task-1'
    });
    expect(r3.state.phase).toBe('deploying');
    expect(r3.state.heldTaskIds).toEqual([]);
    expect(r3.effects).toEqual([{ kind: 'emit_release_pop', taskId: 'task-1' }]);

    // 4. Deploy finishes while dispatcher is STILL streaming closing confirmation:
    //    retracts cleanly instead of looping back into a phantom Phase 1 forge
    const r4 = reduceForgeState(r3.state, { kind: 'deploy_finished', deploySeq: 1 });
    expect(r4.state.phase).toBe('retracting');
    expect(r4.state.currentDeploy).toBeNull();
    expect(r4.effects).toEqual([{ kind: 'schedule_retract', gantrySeq: 1 }]);

    // 5. Retract completes -> idle
    const r5 = reduceForgeState(r4.state, { kind: 'retract_finished', gantrySeq: 1 });
    expect(r5.state.phase).toBe('idle');

    // 6. Stream finishes later -> remains cleanly idle
    const r6 = reduceForgeState(r5.state, { kind: 'set_forging', forging: false });
    expect(r6.state.phase).toBe('idle');
    expect(r6.state.spawnedInCurrentWave).toBe(false);
    expect(r6.effects).toEqual([]);
  });

  test('forging -> retracting -> idle when prompt finishes WITHOUT spawning any thread', () => {
    const r1 = reduceForgeState(INITIAL_FORGE_STATE, { kind: 'set_forging', forging: true });
    expect(r1.state.phase).toBe('forging');

    const r2 = reduceForgeState(r1.state, { kind: 'set_forging', forging: false });
    expect(r2.state.phase).toBe('retracting');
    expect(r2.state.heldTaskIds).toEqual([]);
    expect(r2.state.currentDeploy).toBeNull();
    expect(r2.effects).toEqual([{ kind: 'schedule_retract', gantrySeq: 1 }]);

    const r3 = reduceForgeState(r2.state, { kind: 'retract_finished', gantrySeq: 1 });
    expect(r3.state.phase).toBe('idle');
    expect(r3.effects).toEqual([]);
  });

  test('multi-thread spawn from one prompt deploys robots sequentially out of the same gantry', () => {
    const r1 = reduceForgeState(INITIAL_FORGE_STATE, { kind: 'set_forging', forging: true });
    const item1 = makeItem('task-1');
    const item2 = makeItem('task-2');
    const item3 = makeItem('task-3', OUTER_RADIUS_DUAL);

    // First two arrive in a single batch
    const r2 = reduceForgeState(r1.state, { kind: 'tasks_spawned', items: [item1, item2] });
    expect(r2.state.phase).toBe('deploying');
    expect(r2.state.gantrySeq).toBe(1);
    expect(r2.state.deploySeq).toBe(1);
    expect(r2.state.currentDeploy?.taskId).toBe('task-1');
    expect(r2.state.deployQueue.map((i) => i.taskId)).toEqual(['task-2']);
    expect(r2.state.heldTaskIds).toEqual(['task-1', 'task-2']);

    // Third arrives while first is still deploying
    const r3 = reduceForgeState(r2.state, { kind: 'tasks_spawned', items: [item3] });
    expect(r3.state.deployQueue.map((i) => i.taskId)).toEqual(['task-2', 'task-3']);
    expect(r3.state.heldTaskIds).toEqual(['task-1', 'task-2', 'task-3']);

    // Release and finish task-1 -> immediately promotes task-2 on same gantrySeq
    const r4 = reduceForgeState(r3.state, {
      kind: 'deploy_released',
      deploySeq: 1,
      taskId: 'task-1'
    });
    expect(r4.state.heldTaskIds).toEqual(['task-2', 'task-3']);

    const r5 = reduceForgeState(r4.state, { kind: 'deploy_finished', deploySeq: 1 });
    expect(r5.state.phase).toBe('deploying');
    expect(r5.state.gantrySeq).toBe(1);
    expect(r5.state.deploySeq).toBe(2);
    expect(r5.state.deployFromIdle).toBe(false);
    expect(r5.state.currentDeploy?.taskId).toBe('task-2');
    expect(r5.state.deployQueue.map((i) => i.taskId)).toEqual(['task-3']);
    expect(r5.effects).toEqual([
      { kind: 'schedule_deploy', deploySeq: 2, taskId: 'task-2', fromIdle: false }
    ]);

    // Release and finish task-2 -> promotes task-3
    const r6 = reduceForgeState(r5.state, {
      kind: 'deploy_released',
      deploySeq: 2,
      taskId: 'task-2'
    });
    const r7 = reduceForgeState(r6.state, { kind: 'deploy_finished', deploySeq: 2 });
    expect(r7.state.currentDeploy?.taskId).toBe('task-3');
    expect(r7.state.deploySeq).toBe(3);
    expect(r7.state.deployQueue).toEqual([]);

    // Release and finish task-3 -> finally retracts once
    const r8 = reduceForgeState(r7.state, {
      kind: 'deploy_released',
      deploySeq: 3,
      taskId: 'task-3'
    });
    expect(r8.state.heldTaskIds).toEqual([]);
    const r9 = reduceForgeState(r8.state, { kind: 'deploy_finished', deploySeq: 3 });
    expect(r9.state.phase).toBe('retracting');
    expect(r9.effects).toEqual([{ kind: 'schedule_retract', gantrySeq: 1 }]);
  });

  test('new prompt submitted mid-stream (dispatch_started) re-engages Phase 1 forging', () => {
    let state = reduceForgeState(INITIAL_FORGE_STATE, { kind: 'set_forging', forging: true }).state;
    state = reduceForgeState(state, { kind: 'tasks_spawned', items: [makeItem('task-1')] }).state;
    state = reduceForgeState(state, {
      kind: 'deploy_released',
      deploySeq: 1,
      taskId: 'task-1'
    }).state;
    state = reduceForgeState(state, { kind: 'deploy_finished', deploySeq: 1 }).state;
    expect(state.phase).toBe('retracting');

    // User submits a second prompt while stream is still active and gantry is retracting
    const next = reduceForgeState(state, { kind: 'dispatch_started' });
    expect(next.state.phase).toBe('forging');
    expect(next.state.gantrySeq).toBe(1);
    expect(next.state.spawnedInCurrentWave).toBe(false);

    // Stale retract timer from before dispatch_started is ignored
    const afterStaleRetract = reduceForgeState(next.state, {
      kind: 'retract_finished',
      gantrySeq: 1
    });
    expect(afterStaleRetract.state.phase).toBe('forging');
  });

  test('new prompt submitted while a robot is mid-deploy transitions deploying -> forging after release', () => {
    let state = reduceForgeState(INITIAL_FORGE_STATE, { kind: 'set_forging', forging: true }).state;
    state = reduceForgeState(state, { kind: 'tasks_spawned', items: [makeItem('task-1')] }).state;

    // Second prompt submitted mid-deploy
    state = reduceForgeState(state, { kind: 'dispatch_started' }).state;
    expect(state.phase).toBe('deploying');
    expect(state.spawnedInCurrentWave).toBe(false);

    state = reduceForgeState(state, {
      kind: 'deploy_released',
      deploySeq: 1,
      taskId: 'task-1'
    }).state;

    const done = reduceForgeState(state, { kind: 'deploy_finished', deploySeq: 1 });
    expect(done.state.phase).toBe('forging');
    expect(done.state.gantrySeq).toBe(1);
    expect(done.effects).toEqual([]);
  });

  test('spawning directly from idle uses deployFromIdle timings and retracts cleanly', () => {
    const r1 = reduceForgeState(INITIAL_FORGE_STATE, {
      kind: 'tasks_spawned',
      items: [makeItem('task-x')]
    });
    expect(r1.state.phase).toBe('deploying');
    expect(r1.state.deployFromIdle).toBe(true);
    expect(r1.state.gantrySeq).toBe(1);
    expect(r1.effects).toEqual([
      { kind: 'schedule_deploy', deploySeq: 1, taskId: 'task-x', fromIdle: true }
    ]);

    expect(getDeployTimings(false)).toEqual({
      releaseMs: FORGE_DEPLOY_RELEASE_MS,
      stageMs: FORGE_DEPLOY_STAGE_MS
    });
    expect(getDeployTimings(true)).toEqual({
      releaseMs: FORGE_IDLE_DEPLOY_RELEASE_MS,
      stageMs: FORGE_IDLE_DEPLOY_STAGE_MS
    });
  });

  test('removing a task while it is mid-deploy promotes next queued bot or retracts without hanging', () => {
    let state = reduceForgeState(INITIAL_FORGE_STATE, { kind: 'set_forging', forging: true }).state;
    state = reduceForgeState(state, {
      kind: 'tasks_spawned',
      items: [makeItem('task-1'), makeItem('task-2')]
    }).state;

    // Cancel task-1 before it releases -> immediately promotes task-2
    const r1 = reduceForgeState(state, { kind: 'tasks_removed', taskIds: ['task-1'] });
    expect(r1.state.phase).toBe('deploying');
    expect(r1.state.currentDeploy?.taskId).toBe('task-2');
    expect(r1.state.heldTaskIds).toEqual(['task-2']);
    expect(r1.effects).toEqual([
      { kind: 'schedule_deploy', deploySeq: 2, taskId: 'task-2', fromIdle: false }
    ]);

    // Cancel task-2 as well -> retracts cleanly
    const r2 = reduceForgeState(r1.state, { kind: 'tasks_removed', taskIds: ['task-2'] });
    expect(r2.state.phase).toBe('retracting');
    expect(r2.state.currentDeploy).toBeNull();
    expect(r2.state.heldTaskIds).toEqual([]);
    expect(r2.effects).toEqual([{ kind: 'schedule_retract', gantrySeq: 1 }]);
  });

  test('prefers-reduced-motion skips holding spawned robots and clears forging immediately', () => {
    const r1 = reduceForgeState(INITIAL_FORGE_STATE, {
      kind: 'set_forging',
      forging: true,
      reducedMotion: true
    });
    expect(r1.state.phase).toBe('forging');

    // Spawning a task immediately clears to idle without holding the robot off orbit
    const r2 = reduceForgeState(r1.state, {
      kind: 'tasks_spawned',
      items: [makeItem('task-rm')],
      reducedMotion: true
    });
    expect(r2.state.phase).toBe('idle');
    expect(r2.state.heldTaskIds).toEqual([]);
    expect(r2.effects).toEqual([]);

    // No-spawn stop under reduced motion also clears directly to idle (no retract timer)
    const r3 = reduceForgeState(INITIAL_FORGE_STATE, {
      kind: 'set_forging',
      forging: true,
      reducedMotion: true
    });
    const r4 = reduceForgeState(r3.state, {
      kind: 'set_forging',
      forging: false,
      reducedMotion: true
    });
    expect(r4.state.phase).toBe('idle');
    expect(r4.effects).toEqual([]);
  });
});
