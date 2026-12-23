import { resolveCrewIdentities } from '../../src/lib/orchestratorCrew';
import { FLOOR_REACH } from '../../src/lib/orbit25/art';
import { OrbitEngine, botHit, planetHit, type OrbitView } from '../../src/lib/orbit25/engine';
import {
  FLYBYS,
  FLYBY_KINDS,
  FLYBY_PACING,
  FlybyTraffic,
  drawFlyby,
  type FlybyBrush,
  type FlybyKind,
  type FlybyScene,
  type FlybySet
} from '../../src/lib/orbit25/flybys';
import { ORBIT_TILT, layoutPlanets, type OrbitBot, type OrbitWorld } from '../../src/lib/orbit25/world';

const FAST_PACING = { ...FLYBY_PACING, firstSeconds: [0.5, 1], gapSeconds: [1.5, 4] } as const;

const NOTES: Record<FlybyKind, [motion: string, trail: string]> = {
  star: ['Falls at a shallow angle in open sky', 'Short dithered streak'],
  comet: ['Slow arc over the far side of the disc', 'Dust tail blown away from Roger'],
  satellite: ['Straight, steady drift', 'None, just a blinking tip lamp'],
  courier: ['Level cruise with a slight bob', 'Nine teal puffs'],
  rocket: ['Climbs at 45° and leaves over the top', 'Ember puffs cooling to smoke'],
  hauler: ['Very level, tows three crates', 'A few faint puffs'],
  saucer: ['Glides in, stops for a look, darts off', 'None, chasing rim lamps'],
  whale: ['Long slow swell with a tail beat', 'Sparse star motes'],
  duck: ['Lazy bob, no engine', 'None']
};

const repos = ['clankers', 'atlas-web', 'billing', 'design-kit', 'infra'].map((name, i) => ({ id: `r${i}`, name }));

const bot = (taskId: string, title: string, planet: number, rest: Partial<OrbitBot> = {}): OrbitBot => ({
  taskId,
  title,
  planetId: `r${planet}`,
  pose: 'orbit',
  mood: 'awake',
  sign: null,
  ...rest
});

const calmBots = [
  bot('t1', 'Tidy the settings page', 0),
  bot('t2', 'Speed up search', 0),
  bot('t3', 'Invoice export', 2),
  bot('t4', 'New icon set', 3),
  bot('t5', 'Upgrade the build image', 4, { pose: 'stand', mood: 'asleep' })
];
const waitingBots = [
  bot('t6', 'Plan the sign-in flow', 1, { pose: 'park', sign: 'plan' }),
  bot('t7', 'Pick a chart library', 3, { pose: 'park', sign: 'decision' }),
  bot('t8', 'Retry failed payments', 2, { pose: 'stand', sign: 'review' })
];

const identities = resolveCrewIdentities([...calmBots, ...waitingBots].map((b) => b.taskId));

function need<T extends Element>(selector: string): T {
  const el = document.querySelector<T>(selector);
  if (!el) throw new Error(`Flyby preview: missing ${selector}`);
  return el;
}

const stageEl = need<HTMLElement>('#stage');
const canvas = need<HTMLCanvasElement>('#orbit');
const nowEl = need<HTMLElement>('#now');
const root = document.documentElement;

const view: OrbitView = {
  isQuiet: false,
  sideInset: 0,
  liftedChrome: false,
  coverRight: 0,
  hoveredTaskId: null,
  hoveredPlanetId: null,
  selectedTaskId: null,
  focusedPlanetId: null,
  hasReply: false,
  forging: false
};

const state = { set: 'all' as FlybySet | 'all', isFast: true, hasWaiting: true };
let traffic = makeTraffic();

function makeTraffic(): FlybyTraffic {
  const kinds = FLYBY_KINDS.filter((k) => state.set === 'all' || FLYBYS[k].set === state.set);
  return new FlybyTraffic(kinds, state.isFast ? FAST_PACING : FLYBY_PACING);
}

const isLight = () => root.dataset.theme === 'light';
const engine = new OrbitEngine(canvas, view);
// why: the preview draws inside the real engine without changing it, so it reaches past `private`.
const inside = engine as unknown as {
  stage: { centerX: number; centerY: number; radius: number; unit: number };
  bots: { plan: OrbitBot; at: { x: number; y: number } }[];
  width: number;
  height: number;
  isStill: boolean;
  stamp: FlybyBrush['stamp'];
  dot: FlybyBrush['dot'];
  step: (dt: number) => void;
  paintSky: () => void;
  paintShadows: () => void;
};

const brush: FlybyBrush = {
  stamp: (...args) => inside.stamp(...args),
  dot: (...args) => inside.dot(...args)
};

function scene(): FlybyScene {
  const { stage } = inside;
  const floorHalfWidth = view.isQuiet ? 0 : stage.radius * FLOOR_REACH;
  return {
    width: inside.width,
    height: inside.height,
    insetLeft: 0,
    insetRight: 0,
    centerX: stage.centerX,
    centerY: stage.centerY,
    floorHalfWidth,
    floorHalfHeight: floorHalfWidth * ORBIT_TILT,
    unit: stage.unit,
    isQuiet: view.isQuiet,
    waiting: inside.bots.filter((b) => b.plan.sign).map((b) => b.at),
    isHeld: view.hoveredTaskId !== null || view.hoveredPlanetId !== null
  };
}

const { step, paintSky, paintShadows } = inside;
inside.step = (dt) => {
  step.call(engine, dt);
  if (!inside.isStill) traffic.step(dt, scene());
  const label = traffic.active ? FLYBYS[traffic.active].label : inside.isStill ? 'Off: reduced motion' : 'Clear sky';
  if (nowEl.textContent !== label) nowEl.textContent = label;
};
inside.paintSky = () => {
  paintSky.call(engine);
  traffic.draw('sky', brush, scene(), isLight());
};
inside.paintShadows = () => {
  paintShadows.call(engine);
  traffic.draw('over', brush, scene(), isLight());
};
Object.defineProperty(engine, 'isBusy', { get: () => traffic.needsEveryFrame });

function syncWorld(): void {
  const bots = state.hasWaiting ? [...calmBots, ...waitingBots] : calmBots;
  const counts: Record<string, number> = {};
  for (const { planetId } of bots) if (planetId) counts[planetId] = (counts[planetId] ?? 0) + 1;
  const world: OrbitWorld = { planets: layoutPlanets(repos, repos, counts), bots };
  engine.sync(world, identities, () => 'closed');

  stageEl.querySelectorAll('.hit').forEach((el) => el.remove());
  for (const planet of world.planets) {
    const el = document.createElement('div');
    el.className = 'hit';
    el.innerHTML = `<span class="planet-name">${planet.name}<small>${planet.threadCount}</small></span>`;
    el.onpointerenter = () => (view.hoveredPlanetId = planet.id);
    el.onpointerleave = () => (view.hoveredPlanetId = null);
    stageEl.append(el);
    engine.registerHit(planetHit(planet.id), el);
  }
  for (const { taskId, title } of bots) {
    const el = document.createElement('div');
    el.className = 'hit';
    el.innerHTML = `<span class="tip">${title}</span>`;
    el.onpointerenter = () => (view.hoveredTaskId = taskId);
    el.onpointerleave = () => (view.hoveredTaskId = null);
    stageEl.append(el);
    engine.registerHit(botHit(taskId), el);
  }
}

const SETS: Record<string, (value: string) => void> = {
  set: (v) => {
    state.set = v as typeof state.set;
    traffic = makeTraffic();
  },
  pace: (v) => {
    state.isFast = v === 'fast';
    traffic = makeTraffic();
  },
  threads: (v) => {
    state.hasWaiting = v === 'waiting';
    syncWorld();
  },
  orbit: (v) => {
    view.isQuiet = v === 'light';
    traffic = makeTraffic();
  },
  theme: (v) => (root.dataset.theme = v)
};

document.querySelectorAll<HTMLElement>('[data-control]').forEach((group) => {
  const buttons = [...group.querySelectorAll('button')];
  for (const button of buttons) {
    button.onclick = () => {
      for (const b of buttons) b.setAttribute('aria-pressed', String(b === button));
      SETS[group.dataset.control ?? '']?.(button.value);
    };
  }
});

const share = FLYBY_KINDS.reduce((sum, k) => sum + FLYBYS[k].weight, 0);
const cards = FLYBY_KINDS.map((kind) => {
  const spec = FLYBYS[kind];
  const [motion, trail] = NOTES[kind];
  const card = document.createElement('article');
  card.innerHTML = `
    <canvas aria-hidden="true"></canvas>
    <header><h3>${spec.label}</h3><button type="button">Send now</button></header>
    <dl>
      <div><dt>Path</dt><dd>${motion}</dd></div>
      <div><dt>Trail</dt><dd>${trail}</dd></div>
      <div><dt>Speed</dt><dd>${spec.pixelsPerSecond} px/s</dd></div>
      <div><dt>Share</dt><dd>${Math.round((spec.weight / share) * 100)}% of flybys</dd></div>
    </dl>`;
  const button = card.querySelector('button');
  if (button) {
    button.onclick = () => {
      const isSent = traffic.send(kind, scene());
      button.textContent = isSent ? 'Sent' : 'No clear path';
      setTimeout(() => (button.textContent = 'Send now'), 1200);
      stageEl.scrollIntoView({ behavior: inside.isStill ? 'auto' : 'smooth', block: 'nearest' });
    };
  }
  need(`[data-cast="${spec.set}"]`).append(card);
  const swatch = card.querySelector('canvas');
  const ctx = swatch?.getContext('2d');
  if (!swatch || !ctx) throw new Error('Flyby preview: no 2D canvas');
  return { kind, swatch, ctx };
});

function paintCards(ms: number): void {
  const ratio = Math.min(devicePixelRatio || 1, 2);
  for (const { kind, swatch, ctx } of cards) {
    const w = swatch.clientWidth;
    const h = swatch.clientHeight;
    if (swatch.width !== Math.floor(w * ratio) || swatch.height !== Math.floor(h * ratio)) {
      swatch.width = Math.floor(w * ratio);
      swatch.height = Math.floor(h * ratio);
    }
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.imageSmoothingEnabled = false;
    ctx.globalAlpha = 1;
    ctx.fillStyle = isLight() ? '#d5dae7' : '#131620';
    ctx.fillRect(0, 0, w, h);
    const spec = FLYBYS[kind];
    const unit = 2.1;
    const snap = (v: number) => Math.round(v * ratio) / ratio;
    const local: FlybyBrush = {
      stamp: (image, x, y, pixel, alpha) => {
        ctx.globalAlpha = alpha;
        ctx.drawImage(image, snap(x - (image.width * pixel) / 2), snap(y - (image.height * pixel) / 2), image.width * pixel, image.height * pixel);
      },
      dot: (x, y, size, color, alpha) => {
        ctx.globalAlpha = alpha;
        ctx.fillStyle = color;
        ctx.fillRect(snap(x - size / 2), snap(y - size / 2), size, size);
      }
    };
    const isDiagonal = kind === 'rocket';
    const from = isDiagonal ? { x: w / 2 - h, y: h * 1.5 } : { x: -70, y: kind === 'star' ? h * 0.1 : h / 2 };
    const to = isDiagonal ? { x: w / 2 + h, y: -h * 0.5 } : { x: w + 70, y: kind === 'star' ? h * 0.9 : h / 2 };
    const seconds = Math.hypot(to.x - from.x, to.y - from.y) / (spec.pixelsPerSecond * unit);
    const pause = kind === 'star' ? 1.6 : 0.4;
    const age = inside.isStill ? seconds / 2 : (ms / 1000) % (seconds + pause);
    if (age > seconds) continue;
    drawFlyby(local, { kind, from, to, bend: 0, seconds, unit, direction: 1 }, age, { centerX: w * 0.6, centerY: h * 3 }, isLight());
  }
  requestAnimationFrame(paintCards);
}

window.addEventListener('pointermove', (e) => {
  const box = canvas.getBoundingClientRect();
  engine.setPointer(((e.clientX - box.left) / box.width) * 2 - 1, ((e.clientY - box.top) / box.height) * 2 - 1);
});

syncWorld();
engine.start();
requestAnimationFrame(paintCards);
Object.assign(window, { flybyPreview: { send: (kind: FlybyKind) => traffic.send(kind, scene()) } });
