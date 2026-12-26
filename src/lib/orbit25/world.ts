import type { ThreadsHudGroups } from '../orchestratorThreadsHud';
import type { OrchDeckCard } from '../stores/orchestrator.svelte';
import { isLiveTaskStatus } from '../orchestratorActivity';
import { parentOf } from '../orchestratorSubthreads';
import { isPlanDecision } from '../orchestratorPlanCard';
import type { OrchTask } from '../types';

export type OrbitSign = 'plan' | 'decision' | 'permission' | 'review';
export type OrbitPose = 'orbit' | 'park' | 'stand';
export type OrbitMood = 'awake' | 'asleep' | 'failed';

export interface OrbitRepo {
  id: string;
  name: string;
}

export interface OrbitPlanet {
  id: string;
  name: string;
  style: number;
  ring: number;
  angle: number;
  scale: number;
  threadCount: number;
}

export interface OrbitBot {
  taskId: string;
  title: string;
  planetId: string | null;
  pose: OrbitPose;
  mood: OrbitMood;
  sign: OrbitSign | null;
}

export interface OrbitWorld {
  planets: OrbitPlanet[];
  bots: OrbitBot[];
}

export const ORBIT_FILL_PLANETS = 5;
const CROWDED_PLANETS = 6;
const INNER_RING = 0.5;
const FIRST_ANGLE = 3.96;

export function deckCardSign(card: OrchDeckCard): OrbitSign | null {
  switch (card.kind) {
    case 'decision':
      return isPlanDecision(card.decision) ? 'plan' : 'decision';
    case 'permission':
    case 'approval':
      return 'permission';
    case 'review':
    case 'results':
      return 'review';
    case 'chat':
    case 'reply':
    case 'mcp_setup':
    case 'blocked':
      return null;
  }
}

export function signsByTask(cards: readonly OrchDeckCard[]): Record<string, OrbitSign> {
  const signs: Record<string, OrbitSign> = {};
  for (const card of cards) {
    const sign = deckCardSign(card);
    if (!card.task || !sign) continue;
    const taskIds = ('ask' in card && card.ask?.taskIds) || [card.task.id];
    for (const id of taskIds) signs[id] ??= sign;
  }
  return signs;
}

export function selectOrbitTasks(
  tasks: readonly OrchTask[],
  taskById: Readonly<Record<string, OrchTask>>,
  cardKeyByTaskId: Readonly<Record<string, string>>
): OrchTask[] {
  // why: a finished sub-thread is judged on its parent's card, so it must not ask for attention itself.
  return tasks.filter(
    (task) =>
      !parentOf(task, taskById) ||
      isLiveTaskStatus(task.status) ||
      cardKeyByTaskId[task.id] !== undefined
  );
}

function selectRepos(repos: readonly OrbitRepo[], busyIds: ReadonlySet<string>): OrbitRepo[] {
  let quietSlots = Math.max(0, ORBIT_FILL_PLANETS - busyIds.size);
  return repos.filter((repo) => busyIds.has(repo.id) || quietSlots-- > 0);
}

export function layoutPlanets(
  repos: readonly OrbitRepo[],
  shown: readonly OrbitRepo[],
  countByRepo: Readonly<Record<string, number>>
): OrbitPlanet[] {
  const total = shown.length;
  // why: neighbouring rings sit two steps apart so their planets don't line up beside each other.
  const step = ((total % 2 === 1 && total > 3 ? 2 : 1) * Math.PI * 2) / Math.max(1, total);
  return shown.map((repo, i) => ({
    id: repo.id,
    name: repo.name,
    style: repos.findIndex((r) => r.id === repo.id),
    ring: total === 1 ? 0.75 : INNER_RING + ((1 - INNER_RING) * i) / (total - 1),
    angle: FIRST_ANGLE + i * step,
    scale: Math.min(1, CROWDED_PLANETS / total),
    threadCount: countByRepo[repo.id] ?? 0
  }));
}

export function buildOrbitWorld(input: {
  repos: readonly OrbitRepo[];
  groups: Pick<ThreadsHudGroups, 'attention' | 'working' | 'blocked' | 'paused' | 'ended'>;
  signs: Readonly<Record<string, OrbitSign>>;
}): OrbitWorld {
  const { repos, groups, signs } = input;
  const known = new Set(repos.map((r) => r.id));
  const planetIdOf = (task: OrchTask) =>
    task.project_id && known.has(task.project_id) ? task.project_id : null;

  const bot = (task: OrchTask, pose: OrbitPose, mood: OrbitMood, sign: OrbitSign | null): OrbitBot => ({
    taskId: task.id,
    title: task.title,
    planetId: planetIdOf(task),
    pose,
    mood,
    sign
  });

  const bots = [
    ...groups.attention.map((task) => {
      const sign = signs[task.id] ?? (task.status === 'ready_to_ship' ? 'review' : 'decision');
      return bot(task, sign === 'review' ? 'stand' : 'park', 'awake', sign);
    }),
    ...groups.working.map((task) => bot(task, 'orbit', 'awake', null)),
    ...groups.blocked.map((task) => bot(task, 'stand', 'asleep', null)),
    ...groups.paused.map((task) => bot(task, 'stand', 'asleep', null)),
    ...groups.ended
      .filter((task) => task.status === 'failed')
      .map((task) => bot(task, 'stand', 'failed', null))
  ];

  const countByRepo: Record<string, number> = {};
  for (const { planetId } of bots) {
    if (planetId) countByRepo[planetId] = (countByRepo[planetId] ?? 0) + 1;
  }
  const shown = selectRepos(repos, new Set(Object.keys(countByRepo)));
  return { planets: layoutPlanets(repos, shown, countByRepo), bots };
}

export interface OrbitStage {
  centerX: number;
  centerY: number;
  radius: number;
  unit: number;
}

export const ORBIT_TILT = 0.62;
export const ORBIT_EDGE = 1.13;

export function computeOrbitStage(input: {
  width: number;
  height: number;
  sideInset: number;
  liftedChrome: boolean;
  isQuiet: boolean;
}): OrbitStage {
  const halfWidth = input.width / 2 - input.sideInset - 14;
  const halfHeight = input.height / 2 - (input.liftedChrome ? 165 : 122);
  const room = Math.min(halfWidth / ORBIT_EDGE, halfHeight / ORBIT_TILT);
  const radius = input.isQuiet
    ? Math.max(110, Math.min(270, room * 0.8))
    : Math.max(120, room);
  return {
    centerX: input.width / 2,
    centerY: input.height / 2,
    radius,
    unit: input.isQuiet
      ? Math.min(0.85, Math.max(0.55, radius / 330))
      : Math.min(1.5, Math.max(0.62, radius / 370))
  };
}
