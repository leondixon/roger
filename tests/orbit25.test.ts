import { describe, expect, test } from 'bun:test';
import { botHoverLook, orbitBotFaceState } from '../src/lib/orbit25/engine';
import {
  ORBIT_FILL_PLANETS,
  buildOrbitWorld,
  computeOrbitStage,
  selectOrbitTasks,
  signsByTask,
  type OrbitBot,
  type OrbitRepo
} from '../src/lib/orbit25/world';
import type { OrchDeckCard } from '../src/lib/stores/orchestrator.svelte';
import type { OrchTask } from '../src/lib/types';

const repos: OrbitRepo[] = Array.from({ length: 8 }, (_, i) => ({ id: `r${i}`, name: `repo-${i}` }));

function task(id: string, project: string | null, status: OrchTask['status'] = 'running'): OrchTask {
  return { id, title: `Task ${id}`, status, project_id: project } as OrchTask;
}

function groups(overrides: Partial<Parameters<typeof buildOrbitWorld>[0]['groups']> = {}) {
  return { attention: [], working: [], blocked: [], paused: [], ended: [], ...overrides };
}

describe('2.5D orbit world', () => {
  test('fills the sky with a few quiet repos when nothing is running', () => {
    const world = buildOrbitWorld({ repos, groups: groups(), signs: {} });
    expect(world.planets.map((p) => p.id)).toEqual(['r0', 'r1', 'r2', 'r3', 'r4']);
    expect(world.planets).toHaveLength(ORBIT_FILL_PLANETS);
    expect(world.bots).toEqual([]);
  });

  test('always shows a repo with threads and keeps its planet style', () => {
    const world = buildOrbitWorld({
      repos,
      groups: groups({ working: [task('a', 'r7'), task('b', 'r7')] }),
      signs: {}
    });
    const planet = world.planets.find((p) => p.id === 'r7');
    expect(planet?.threadCount).toBe(2);
    expect(planet?.style).toBe(7);
    expect(world.planets).toHaveLength(ORBIT_FILL_PLANETS);
  });

  test('threads without a known repo stay with Roger', () => {
    const world = buildOrbitWorld({
      repos,
      groups: groups({ working: [task('a', null), task('b', 'deleted-repo')] }),
      signs: {}
    });
    expect(world.bots.map((b) => b.planetId)).toEqual([null, null]);
  });

  test('each thread state gets its own pose', () => {
    const world = buildOrbitWorld({
      repos,
      groups: groups({
        attention: [
          task('plan', 'r0', 'needs_decision'),
          task('ready', 'r0', 'ready_to_ship'),
          task('ask', 'r0', 'needs_decision')
        ],
        working: [task('work', 'r1')],
        blocked: [task('held', 'r1')],
        ended: [task('failed', 'r2', 'failed'), task('cancelled', 'r2', 'cancelled')]
      }),
      signs: { plan: 'plan' }
    });
    const look = Object.fromEntries(world.bots.map((b) => [b.taskId, [b.pose, b.mood, b.sign]]));
    expect(look).toEqual({
      plan: ['park', 'awake', 'plan'],
      ready: ['stand', 'awake', 'review'],
      ask: ['park', 'awake', 'decision'],
      work: ['orbit', 'awake', null],
      held: ['stand', 'asleep', null],
      failed: ['stand', 'failed', null]
    });
  });
});

describe('2.5D orbit sub-threads', () => {
  const parent = task('p', 'r0', 'paused');
  const sub = (id: string, status: OrchTask['status']) => ({ ...task(id, 'r0', status), parent_task_id: 'p' });

  test('shows sub-threads that work or ask, and leaves finished ones to the parent', () => {
    const tasks = [parent, sub('works', 'running'), sub('asks', 'needs_decision'), sub('done', 'ready_to_ship')];
    const byId = Object.fromEntries(tasks.map((t) => [t.id, t]));
    const shown = selectOrbitTasks(tasks, byId, { asks: 'decision:1' });
    expect(shown.map((t) => t.id)).toEqual(['p', 'works', 'asks']);
  });

  test('a results card flags the parent, and a shared question marks every sub-thread asking it', () => {
    const cards = [
      { key: 'decision:1', kind: 'results', task: parent, decision: {} },
      { key: 'approval:1', kind: 'approval', task: sub('a', 'running'), approval: {}, ask: { parent, taskIds: ['a', 'b'] } }
    ] as unknown as OrchDeckCard[];
    expect(signsByTask(cards)).toEqual({ p: 'review', a: 'permission', b: 'permission' });
  });
});

describe('2.5D orbit layout', () => {
  test('side panels shrink the system but never move its centre', () => {
    const open = computeOrbitStage({ width: 1500, height: 1000, sideInset: 0, liftedChrome: false, isQuiet: false });
    const inset = computeOrbitStage({ width: 1500, height: 1000, sideInset: 296, liftedChrome: false, isQuiet: false });
    expect([inset.centerX, inset.centerY]).toEqual([open.centerX, open.centerY]);
    expect(inset.radius).toBeLessThan(open.radius);
  });

  test('the light style stays small however big the window is', () => {
    const room = { width: 2400, height: 1500, sideInset: 0, liftedChrome: false };
    const full = computeOrbitStage({ ...room, isQuiet: false });
    const light = computeOrbitStage({ ...room, isQuiet: true });
    expect(light.radius).toBeLessThan(full.radius / 2);
    expect(light.unit).toBeLessThan(full.unit);
  });
});

describe('2.5D orbit bot hover look', () => {
  test('waiting bots stay calm when idle and restore full color immediately when lit', () => {
    expect(botHoverLook('park', 'awake', false, 0, true, 0)).toEqual({
      alpha: 1,
      botAlpha: 0.84,
      signAlpha: 0.76,
      calm: true,
      colorMood: 'awake'
    });
    expect(botHoverLook('park', 'awake', true, 0.62, true, 0)).toEqual({
      alpha: 1,
      botAlpha: 1,
      signAlpha: 1,
      calm: false,
      colorMood: 'awake'
    });
  });

  test('asleep bots restore awake color palette when lit while failed bots keep red eyes', () => {
    expect(botHoverLook('stand', 'asleep', true, 0.62, true, 0).colorMood).toBe('awake');
    expect(botHoverLook('stand', 'asleep', false, 0, true, 0).colorMood).toBe('asleep');
    expect(botHoverLook('stand', 'failed', true, 0, true, 0).colorMood).toBe('failed');
  });
});

describe('2.5D orbit bot face state', () => {
  const bot = (pose: OrbitBot['pose'], sign: OrbitBot['sign'] = null): OrbitBot => ({
    taskId: 't1',
    title: 'Task',
    planetId: 'r0',
    pose,
    mood: 'awake',
    sign
  });

  test('maps lifecycle, mood, pose, and sign to robot face states', () => {
    expect(orbitBotFaceState(bot('orbit'), 'failed', { forging: true, goingHome: true })).toBe('starting');
    expect(orbitBotFaceState(bot('orbit'), 'failed', { goingHome: true })).toBe('done');
    expect(orbitBotFaceState(bot('orbit'), 'failed')).toBe('failed');
    expect(orbitBotFaceState(bot('park'), 'asleep')).toBe('asleep');
    expect(orbitBotFaceState(bot('orbit'), 'awake')).toBe('working');
    expect(orbitBotFaceState(bot('park', 'decision'), 'awake')).toBe('needs_you');
    expect(orbitBotFaceState(bot('stand', 'review'), 'awake')).toBe('review');
    expect(orbitBotFaceState(bot('stand'), 'awake')).toBe('idle');
  });
});
