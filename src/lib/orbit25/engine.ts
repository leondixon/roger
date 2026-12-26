import type { CrewThreadIdentity } from '../orchestratorCrew';
import type { FrameRecorder } from '../perfMonitor';
import {
  ROBOT_TICK_MS,
  ROGER_NOD_TICKS,
  robotFrameKey,
  type RobotFaceState
} from '../robotFaces';
import {
  FLOOR_HALF,
  FLOOR_REACH,
  HAZE_HEIGHT,
  HAZE_WIDTH,
  clamp,
  createPlanetCanvas,
  lerp,
  mixHex,
  paintBot,
  paintFloor,
  paintHaze,
  paintPlanet,
  paintRing,
  paintRocks,
  paintRoger,
  paintShadow,
  paintSign,
  planetStyle,
  signColor,
  type PlanetStyle
} from './art';
import {
  ORBIT_TILT,
  computeOrbitStage,
  type OrbitBot,
  type OrbitMood,
  type OrbitPlanet,
  type OrbitPose,
  type OrbitSign,
  type OrbitStage,
  type OrbitWorld
} from './world';

const { sin, cos, min, max, hypot, floor, ceil, round, random, exp, PI } = Math;
const TAU = PI * 2;

/** why: drifting planets don't need every display frame; flights and slides do. */
const DRIFT_FRAME_MS = 30;
const QUIET_DRIFT_FRAME_MS = 50;
const QUIET_PACE = 0.4;
const QUIET_REST = 0.62;
const QUIET_LAP_SCALE = 0.74;
const FLIGHT_SECONDS = 1.5;
const FORGE_SECONDS = 1.25;
const PLANET_PIXEL = 2.6;
const BOT_PIXEL = 1.35;
const ROGER_PIXEL = 5.4;
const ROGER_RADIUS = 46;
const DIMMED = 0.68;
const MAX_SPARKS = 400;

export const ROGER_HIT = 'roger';
export const planetHit = (id: string): string => `planet:${id}`;
export const botHit = (taskId: string): string => `bot:${taskId}`;

export function orbitBotFaceState(
  plan: OrbitBot,
  colorMood: OrbitMood,
  options: { forging?: boolean; goingHome?: boolean } = {}
): RobotFaceState {
  if (options.forging) return 'starting';
  if (options.goingHome) return 'done';
  if (colorMood === 'failed') return 'failed';
  if (colorMood === 'asleep') return 'asleep';
  if (plan.pose === 'orbit') return 'working';
  if (plan.pose === 'park') return 'needs_you';
  if (plan.sign === 'review') return 'review';
  return 'idle';
}

export function botHoverLook(
  pose: OrbitPose,
  mood: OrbitMood,
  isLit: boolean,
  hostDim: number,
  isSettled: boolean,
  hot: number
): { alpha: number; botAlpha: number; signAlpha: number; calm: boolean; colorMood: OrbitMood } {
  const isWaiting = pose === 'park';
  const alpha = isSettled && !isLit ? 1 - hostDim * DIMMED : 1;
  return {
    alpha,
    botAlpha: isWaiting && !isLit ? alpha * lerp(0.84, 1, hot) : alpha,
    signAlpha: isLit ? 1 : alpha * lerp(0.76, 1, hot),
    calm: isWaiting && !isLit,
    colorMood: isLit && mood === 'asleep' ? 'awake' : mood
  };
}

export interface OrbitView {
  isQuiet: boolean;
  sideInset: number;
  liftedChrome: boolean;
  hoveredTaskId: string | null;
  hoveredPlanetId: string | null;
  selectedTaskId: string | null;
  focusedPlanetId: string | null;
  hasReply: boolean;
  forging: boolean;
}

export type RetireReason = 'merged' | 'closed';

interface Point {
  x: number;
  y: number;
  scale: number;
  depth: number;
}

interface PlanetBody {
  plan: OrbitPlanet;
  art: PlanetStyle;
  canvas: HTMLCanvasElement;
  rings: { back: HTMLCanvasElement; front: HTMLCanvasElement } | null;
  paintKey: string;
  angle: number;
  ring: number;
  size: number;
  spin: number;
  activity: number;
  hot: number;
  focus: number;
  dim: number;
  leaving: boolean;
  at: Point;
  radius: number;
}

interface BotBody {
  plan: OrbitBot;
  identity: CrewThreadIdentity;
  phase: number;
  lapOffset: number | null;
  at: Point;
  from: Point;
  flight: number;
  forge: number;
  hot: number;
  nextSpark: number;
  goingHome: boolean;
}

interface Spark {
  x: number;
  y: number;
  vx: number;
  vy: number;
  age: number;
  life: number;
  size: number;
  color: string;
  gravity: number;
}

interface Rock {
  angle: number;
  ring: number;
  drop: number;
  kind: number;
  scale: number;
}

interface Star {
  x: number;
  y: number;
  layer: number;
  tone: number;
}

type Draw = () => void;

function easeInOut(k: number): number {
  return k < 0.5 ? 4 * k * k * k : 1 - (2 - 2 * k) ** 3 / 2;
}

function approach(value: number, target: number, k: number): number {
  return value + (target - value) * k;
}

export class OrbitEngine {
  private readonly ctx: CanvasRenderingContext2D;
  private readonly reducedMotion = window.matchMedia('(prefers-reduced-motion: reduce)');
  private readonly hits = new Map<string, HTMLElement>();
  private readonly sprites = new Map<string, HTMLCanvasElement>();
  private readonly shadow = paintShadow();
  private readonly rocks: Rock[] = Array.from({ length: 64 }, (_, i) => ({
    angle: (i / 64) * TAU + random() * 0.09,
    ring: 1.13 + random() * 0.13,
    drop: (random() - 0.5) * 8,
    kind: floor(random() ** 1.6 * 4),
    scale: 0.8 + random() * 0.5
  }));
  private readonly stars: Star[] = Array.from({ length: 150 }, () => ({
    x: random(),
    y: random(),
    layer: floor(random() * 3),
    tone: random()
  }));

  private planets: PlanetBody[] = [];
  private bots: BotBody[] = [];
  private sparks: Spark[] = [];
  private scenery: {
    light: boolean;
    sky: string;
    floor: HTMLCanvasElement;
    haze: HTMLCanvasElement;
    rocks: HTMLCanvasElement[];
  } | null = null;

  private frameId = 0;
  private lastMs = 0;
  private rogerNodStartMs: number | null = null;
  private time = 0;
  private flow = 1;
  private flare = 0;
  private turn = 0;
  private pointer = { x: 0, y: 0 };
  private parallax = { x: 0, y: 0 };
  private width = 0;
  private height = 0;
  private dpr = 1;
  private stage: OrbitStage = { centerX: 0, centerY: 0, radius: 0, unit: 1 };
  private populated = false;
  private recorder: FrameRecorder | null = null;

  constructor(
    private readonly canvas: HTMLCanvasElement,
    private view: OrbitView
  ) {
    const ctx = canvas.getContext('2d');
    if (!ctx) throw new Error('2.5D orbit: this window cannot create a 2D canvas');
    this.ctx = ctx;
  }

  start(): void {
    if (this.frameId) return;
    this.lastMs = performance.now();
    this.frameId = requestAnimationFrame(this.frame);
  }

  stop(): void {
    cancelAnimationFrame(this.frameId);
    this.frameId = 0;
  }

  setView(view: OrbitView): void {
    this.view = view;
  }

  setRecorder(recorder: FrameRecorder | null): void {
    this.recorder = recorder;
  }

  registerHit(key: string, el: HTMLElement): () => void {
    this.hits.set(key, el);
    return () => {
      if (this.hits.get(key) === el) this.hits.delete(key);
    };
  }

  setPointer(x: number, y: number): void {
    this.pointer = { x, y };
  }

  turnBy(radians: number): void {
    this.turn += radians;
  }

  triggerRogerNod(): void {
    if (!this.isStill) this.rogerNodStartMs = performance.now();
  }

  sync(
    world: OrbitWorld,
    identities: Readonly<Record<string, CrewThreadIdentity>>,
    reasonFor: (taskId: string) => RetireReason
  ): void {
    this.syncPlanets(world.planets);
    this.syncBots(world.bots, identities, reasonFor);
    this.populated = true;
  }

  private syncPlanets(plans: readonly OrbitPlanet[]): void {
    const nextIds = new Set(plans.map((p) => p.id));
    for (const body of this.planets) body.leaving = !nextIds.has(body.plan.id);
    for (const plan of plans) {
      const existing = this.planets.find((b) => b.plan.id === plan.id);
      if (existing && existing.plan.style === plan.style) {
        existing.plan = plan;
        continue;
      }
      const art = planetStyle(plan.style);
      const body: PlanetBody = {
        plan,
        art,
        canvas: createPlanetCanvas(art),
        rings: art.ringed ? { back: paintRing(art, 'back'), front: paintRing(art, 'front') } : null,
        paintKey: '',
        angle: plan.angle,
        ring: plan.ring,
        size: this.populated && !existing ? 0 : plan.scale,
        spin: plan.angle * 9,
        activity: 0,
        hot: 0,
        focus: 0,
        dim: 0,
        leaving: false,
        at: { x: 0, y: 0, scale: 1, depth: 0 },
        radius: 1
      };
      this.planets = [...this.planets.filter((b) => b !== existing), body];
    }
  }

  private syncBots(
    plans: readonly OrbitBot[],
    identities: Readonly<Record<string, CrewThreadIdentity>>,
    reasonFor: (taskId: string) => RetireReason
  ): void {
    const nextIds = new Set(plans.map((p) => p.taskId));
    for (const body of [...this.bots]) {
      if (nextIds.has(body.plan.taskId) || body.goingHome) continue;
      if (reasonFor(body.plan.taskId) === 'merged' && !this.isStill) {
        body.goingHome = true;
        this.launchFlight(body);
      } else {
        this.burst(body.at, [body.identity.palette.B, body.identity.palette.M], 30, 1.6);
        this.bots = this.bots.filter((b) => b !== body);
      }
    }

    for (const plan of plans) {
      const identity = identities[plan.taskId];
      if (!identity) continue;
      const existing = this.bots.find((b) => b.plan.taskId === plan.taskId);
      if (existing) {
        const moved =
          existing.goingHome ||
          existing.plan.planetId !== plan.planetId ||
          existing.plan.pose !== plan.pose;
        existing.plan = plan;
        existing.identity = identity;
        existing.goingHome = false;
        if (moved && existing.forge <= 0) this.launchFlight(existing);
        continue;
      }
      const isNew = this.populated && plan.pose === 'orbit' && !this.isStill;
      this.bots.push({
        plan,
        identity,
        phase: random() * TAU,
        lapOffset: null,
        at: { x: 0, y: 0, scale: 1, depth: 0 },
        from: { x: 0, y: 0, scale: 1, depth: 0 },
        flight: 1,
        forge: isNew ? FORGE_SECONDS : 0,
        hot: 0,
        nextSpark: 0,
        goingHome: false
      });
    }
  }

  private get isStill(): boolean {
    return this.reducedMotion.matches;
  }

  private launchFlight(bot: BotBody): void {
    bot.from = { ...bot.at };
    bot.flight = this.isStill ? 1 : 0;
  }

  private get isBusy(): boolean {
    return (
      this.rogerNodStartMs !== null ||
      this.sparks.length > 24 ||
      this.bots.some((b) => b.flight < 1 || b.forge > 0) ||
      this.planets.some((p) => p.focus > 0.01 && p.focus < 0.99)
    );
  }

  private get beatTick(): number {
    return floor(this.lastMs / ROBOT_TICK_MS);
  }

  private readonly frame = (nowMs: number): void => {
    this.frameId = requestAnimationFrame(this.frame);
    if (document.hidden) return;
    this.recorder?.tick(nowMs);
    const driftFrameMs = this.view.isQuiet ? QUIET_DRIFT_FRAME_MS : DRIFT_FRAME_MS;
    if (!this.isBusy && nowMs - this.lastMs < driftFrameMs) return;
    const dt = min(0.05, (nowMs - this.lastMs) / 1000);
    this.lastMs = nowMs;
    const { recorder } = this;
    const startedMs = recorder ? performance.now() : 0;
    if (!this.resize()) return;
    this.refreshScenery();
    this.step(dt);
    this.paint();
    recorder?.draw(nowMs, performance.now() - startedMs);
  };

  private resize(): boolean {
    this.width = this.canvas.clientWidth;
    this.height = this.canvas.clientHeight;
    if (!this.width || !this.height) return false;
    this.dpr = min(window.devicePixelRatio || 1, 2);
    const w = floor(this.width * this.dpr);
    const h = floor(this.height * this.dpr);
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    return true;
  }

  private refreshScenery(): void {
    const root = document.documentElement;
    const light = root.dataset.theme === 'light';
    if (this.scenery?.light === light) return;
    this.scenery = {
      light,
      sky: light ? '#e9ebf1' : '#0d0e11',
      floor: paintFloor(light),
      haze: paintHaze(light),
      rocks: paintRocks(light)
    };
  }

  private step(dt: number): void {
    const { view } = this;
    const isFirst = this.stage.radius === 0;
    const settle = this.isStill || isFirst ? 1 : 1 - exp(-dt * 4);
    const isHovering = view.hoveredTaskId !== null;
    const pace = view.isQuiet ? QUIET_PACE : 1;

    this.flow = approach(this.flow, isHovering ? 0.15 : pace, min(1, dt * 6));
    if (!this.isStill) this.time += dt * this.flow;
    this.flare *= exp(-dt * 1.6);

    const target = computeOrbitStage({
      width: this.width,
      height: this.height,
      sideInset: view.sideInset,
      liftedChrome: view.liftedChrome,
      isQuiet: view.isQuiet
    });
    this.stage = {
      ...target,
      radius: approach(this.stage.radius, target.radius, settle),
      unit: approach(this.stage.unit, target.unit, settle)
    };

    const follow = min(1, dt * 3);
    this.parallax.x = approach(this.parallax.x, this.isStill ? 0 : this.pointer.x, follow);
    this.parallax.y = approach(this.parallax.y, this.isStill ? 0 : this.pointer.y, follow);

    for (const planet of this.planets) this.stepPlanet(planet, dt, settle);
    this.planets = this.planets.filter((p) => !p.leaving || p.size > 0.02);
    this.stepBots(dt, settle);

    for (const spark of this.sparks) {
      spark.age += dt;
      spark.x += spark.vx * dt;
      spark.y += spark.vy * dt;
      spark.vy += spark.gravity * dt;
    }
    this.sparks = this.sparks.filter((s) => s.age < s.life).slice(-MAX_SPARKS);
  }

  private stepPlanet(planet: PlanetBody, dt: number, settle: number): void {
    const { view, stage } = this;
    const { unit } = stage;
    const isFocused = view.focusedPlanetId === planet.plan.id;
    const isHot =
      isFocused ||
      view.hoveredPlanetId === planet.plan.id ||
      this.bots.some(
        (b) => b.plan.planetId === planet.plan.id && b.plan.taskId === view.hoveredTaskId
      );
    const working = this.bots.filter(
      (b) => b.plan.planetId === planet.plan.id && b.plan.pose === 'orbit'
    ).length;

    planet.angle = approach(planet.angle, planet.plan.angle, settle);
    planet.ring = approach(planet.ring, planet.plan.ring, settle);
    planet.size = approach(planet.size, planet.leaving ? 0 : planet.plan.scale, settle);
    planet.focus = approach(planet.focus, isFocused ? 1 : 0, settle);
    planet.dim = approach(planet.dim, this.dimOf(planet, isHot), settle);
    planet.activity = approach(planet.activity, min(1, working * 0.5), min(1, dt * 3));
    planet.hot = approach(planet.hot, isHot ? 1 : 0, min(1, dt * 7));
    if (!this.isStill) planet.spin += dt * this.flow * 0.2;

    const angle = this.orbitAngle(planet.angle);
    const across = cos(angle) * planet.ring;
    const near = sin(angle) * planet.ring;
    const x = stage.centerX + across * stage.radius - this.parallax.x * near * 5;
    const y = stage.centerY + near * stage.radius * ORBIT_TILT;
    const scale = (1 + near * 0.24) * planet.size;
    const k = planet.focus;
    planet.at = {
      x,
      y,
      scale: lerp(scale, scale * 1.35, k),
      depth: near + k * 4
    };
    planet.radius = planet.art.radius * PLANET_PIXEL * unit * planet.at.scale;

    const lightX = stage.centerX - planet.at.x;
    const lightY = stage.centerY - planet.at.y - planet.radius * 0.5;
    const reach = hypot(lightX, lightY) || 1;
    const light = {
      x: round((lightX / reach) * 8) / 8,
      y: round((lightY / reach) * 8) / 8,
      lamps: round(planet.activity * 6)
    };
    const key = `${light.x},${light.y},${light.lamps},${floor(planet.spin * 1.7)},${floor(planet.spin)}`;
    if (key !== planet.paintKey) {
      planet.paintKey = key;
      paintPlanet(planet.canvas, planet.art, planet.spin, light);
    }
  }

  private dimOf(planet: PlanetBody, isHot: boolean): number {
    const { focusedPlanetId, isQuiet } = this.view;
    if (focusedPlanetId) return focusedPlanetId === planet.plan.id ? 0 : 1;
    if (!isQuiet || isHot) return 0;
    const needsYou = this.bots.some(
      (b) => b.plan.planetId === planet.plan.id && b.plan.sign !== null
    );
    return needsYou ? 0 : QUIET_REST;
  }

  private isTuckedAway(bot: BotBody): boolean {
    const { isQuiet, hoveredTaskId, selectedTaskId, focusedPlanetId } = this.view;
    return (
      isQuiet &&
      bot.plan.mood !== 'awake' &&
      bot.flight >= 1 &&
      !bot.goingHome &&
      bot.plan.taskId !== hoveredTaskId &&
      bot.plan.taskId !== selectedTaskId &&
      (focusedPlanetId === null || bot.plan.planetId !== focusedPlanetId)
    );
  }

  private orbitAngle(angle: number): number {
    return angle + this.time * 0.0025 + this.turn;
  }

  private hostOf(bot: BotBody): { at: Point; radius: number; angle: number; topGear: number; gap: number; dim: number } {
    const planet = this.planets.find((p) => p.plan.id === bot.plan.planetId);
    if (planet) {
      return {
        at: planet.at,
        radius: planet.radius,
        angle: planet.angle,
        topGear: planet.art.topGear,
        gap: planet.art.ringed ? 12 : 8,
        dim: planet.dim
      };
    }
    const { centerX, centerY, unit } = this.stage;
    return {
      at: { x: centerX, y: centerY, scale: 1, depth: 0 },
      radius: ROGER_RADIUS * unit,
      angle: 0,
      topGear: 0,
      gap: 12,
      dim: 0
    };
  }

  private lapPoint(bot: BotBody, slot: number, angle: number): Point {
    const host = this.hostOf(bot);
    const u = host.at.scale * this.stage.unit;
    const reach = host.radius + (host.gap + slot * 3) * u;
    const x = cos(angle) * reach;
    const y = sin(angle) * reach * 0.34;
    const lean = 0.2;
    return {
      x: host.at.x + x - y * lean,
      y: host.at.y + y + x * lean,
      scale: host.at.scale * (1 + sin(angle) * 0.12) * (this.view.isQuiet ? QUIET_LAP_SCALE : 1),
      depth: host.at.depth + sin(angle) * 0.05
    };
  }

  private lapAngle(bot: BotBody): number {
    const offset = bot.lapOffset ?? 0;
    return this.isStill ? offset : this.time * 0.07 + this.hostOf(bot).angle * 2 + offset;
  }

  private targetOf(bot: BotBody, slot: number): Point {
    const { stage, time } = this;
    if (bot.goingHome) return { x: stage.centerX, y: stage.centerY, scale: 0.7, depth: 0.02 };
    const host = this.hostOf(bot);
    const u = host.at.scale * stage.unit;
    switch (bot.plan.pose) {
      case 'orbit':
        return this.lapPoint(bot, slot, this.lapAngle(bot));
      case 'park': {
        const bob = this.isStill ? 0 : sin(time * 0.22 + bot.phase) * 1.2 * u;
        // why: 0, +1, -1, +2 … keeps a queue of waiting bots centred over the planet.
        const side = (slot % 2 ? 1 : -1) * ceil(slot / 2);
        return {
          x: host.at.x + side * 28 * u,
          y: host.at.y - host.radius - (host.topGear * 2.6 + 21) * u + bob,
          scale: host.at.scale * 0.96,
          depth: host.at.depth + 0.06
        };
      }
      case 'stand': {
        const angle = -0.55 - slot * 0.75;
        return {
          x: host.at.x + sin(angle) * (host.radius + 11 * u),
          y: host.at.y - cos(angle) * (host.radius + 12 * u),
          scale: host.at.scale,
          depth: host.at.depth - 0.01
        };
      }
    }
  }

  private slotsByBot(): Map<BotBody, number> {
    const counts = new Map<string, number>();
    const slots = new Map<BotBody, number>();
    for (const bot of this.bots) {
      const key = `${bot.plan.planetId}:${bot.goingHome ? 'home' : bot.plan.pose}`;
      const slot = counts.get(key) ?? 0;
      counts.set(key, slot + 1);
      slots.set(bot, slot);
    }
    return slots;
  }

  private spreadLaps(settle: number): void {
    const crews = new Map<string | null, BotBody[]>();
    for (const bot of this.bots) {
      if (bot.plan.pose !== 'orbit' || bot.goingHome) continue;
      crews.set(bot.plan.planetId, [...(crews.get(bot.plan.planetId) ?? []), bot]);
    }
    for (const crew of crews.values()) {
      crew.forEach((bot, i) => {
        // why: a still robot on the far side would stay hidden behind its planet, so all sit in front.
        const offset = this.isStill
          ? ((i + 0.5) / (crew.length + 0.5)) * PI
          : (i / crew.length) * TAU;
        bot.lapOffset =
          bot.lapOffset === null ? offset : approach(bot.lapOffset, offset, settle * 0.4);
      });
    }
  }

  private stepBots(dt: number, settle: number): void {
    const { stage, view } = this;
    this.spreadLaps(settle);
    const slots = this.slotsByBot();

    for (const bot of [...this.bots]) {
      const isLit = [view.hoveredTaskId, view.selectedTaskId].includes(bot.plan.taskId);
      bot.hot = approach(bot.hot, isLit ? 1 : 0, min(1, dt * 9));

      if (bot.forge > 0) {
        this.stepForge(bot, dt);
        continue;
      }
      const target = this.targetOf(bot, slots.get(bot) ?? 0);
      if (bot.flight >= 1) {
        bot.at = target;
      } else {
        this.stepFlight(bot, target, dt);
        if (bot.flight >= 1) this.land(bot);
      }
      this.stepBotSparks(bot, dt);
    }

    if (view.forging && !this.isStill && random() < dt * 14) {
      this.weld(stage.centerX, stage.centerY - 50 * stage.unit);
    }
  }

  private stepForge(bot: BotBody, dt: number): void {
    const { centerX, centerY, unit } = this.stage;
    bot.forge -= dt;
    const built = 1 - max(0, bot.forge) / FORGE_SECONDS;
    bot.at = {
      x: centerX,
      y: centerY - 62 * unit,
      scale: max(0.2, ceil(built * 6) / 6),
      depth: 0.03
    };
    if (random() < dt * 36) this.weld(centerX, centerY - 54 * unit);
    if (bot.forge > 0) return;
    this.flare = 1;
    this.burst(bot.at, ['#ffcf66', bot.identity.palette.B], 26, 2);
    this.launchFlight(bot);
  }

  private stepFlight(bot: BotBody, target: Point, dt: number): void {
    const { from } = bot;
    bot.flight = min(1, bot.flight + dt / FLIGHT_SECONDS);
    const k = easeInOut(bot.flight);
    const lift = sin(PI * k);
    bot.at = {
      x: lerp(from.x, target.x, k),
      y: lerp(from.y, target.y, k) - lift * min(90, hypot(target.x - from.x, target.y - from.y) * 0.28),
      scale: lerp(from.scale, target.scale, k),
      depth: lerp(from.depth, target.depth, k) + lift
    };
    this.sparks.push({
      x: bot.at.x,
      y: bot.at.y,
      vx: (random() - 0.5) * 14,
      vy: (random() - 0.5) * 14,
      age: 0,
      life: 0.6,
      size: 2,
      color: random() < 0.5 ? bot.identity.palette.B : '#ffb84d',
      gravity: 0
    });
  }

  private land(bot: BotBody): void {
    const { palette } = bot.identity;
    if (bot.goingHome) {
      this.flare = 1;
      this.burst(bot.at, ['#ead292', palette.B], 50, 2.6);
      this.bots = this.bots.filter((b) => b !== bot);
    } else if (bot.plan.sign === 'review') {
      this.burst(bot.at, [signColor('review'), '#ffd973', palette.B], 60, 2.6);
    }
  }

  private stepBotSparks(bot: BotBody, dt: number): void {
    if (this.isStill || this.view.isQuiet || bot.flight < 1) return;
    const isWorking = bot.plan.pose === 'orbit';
    if (!isWorking && bot.plan.mood !== 'failed') return;
    bot.nextSpark -= dt * this.flow;
    if (bot.nextSpark > 0) return;
    const { at } = bot;
    if (isWorking) {
      const host = this.hostOf(bot);
      bot.nextSpark = 0.4 + random() * 0.6;
      if (host.dim > 0.1) return;
      this.sparks.push({
        x: at.x,
        y: at.y,
        vx: (host.at.x - at.x) * 1.24,
        vy: (host.at.y - at.y) * 1.24,
        age: 0,
        life: 0.5,
        size: 1,
        color: bot.identity.palette.H,
        gravity: 0
      });
      return;
    }
    bot.nextSpark = 0.4;
    this.sparks.push({
      x: at.x + (random() - 0.5) * 8,
      y: at.y - 8 * this.pixelOf(bot),
      vx: (random() - 0.5) * 7,
      vy: -16 * at.scale,
      age: 0,
      life: 1.4,
      size: 2,
      color: this.scenery?.light ? '#8b91a1' : '#5c5f68',
      gravity: -3
    });
  }

  private weld(x: number, y: number): void {
    const { unit } = this.stage;
    this.burst(
      { x: x + (random() - 0.5) * 26 * unit, y: y + (random() - 0.5) * 20 * unit },
      [random() < 0.5 ? '#ffb840' : '#5ccfff'],
      1,
      0.9
    );
  }

  private burst(at: { x: number; y: number }, colors: readonly string[], count: number, speed: number): void {
    if (this.isStill) return;
    for (let i = 0; i < count; i++) {
      const angle = random() * TAU;
      const v = speed * (14 + random() * 34);
      this.sparks.push({
        x: at.x,
        y: at.y,
        vx: cos(angle) * v,
        vy: sin(angle) * v - speed * 10,
        age: 0,
        life: 0.6 + random() * 0.7,
        size: random() < 0.4 ? 2 : 1,
        color: colors[i % colors.length],
        gravity: 30
      });
    }
  }

  private pixelOf(bot: BotBody): number {
    return BOT_PIXEL * this.stage.unit * bot.at.scale;
  }

  private sprite(key: string, make: () => HTMLCanvasElement): HTMLCanvasElement {
    const cached = this.sprites.get(key);
    if (cached) return cached;
    const canvas = make();
    this.sprites.set(key, canvas);
    return canvas;
  }

  private botSprite(
    identity: CrewThreadIdentity,
    state: RobotFaceState,
    tick: number,
    calm: boolean,
    buildStep?: number
  ): HTMLCanvasElement {
    const key = `${identity.palette.id}:${calm ? 1 : 0}:${robotFrameKey(identity.botId, state, tick, {
      reducedMotion: this.isStill,
      buildStep
    })}`;
    return this.sprite(key, () =>
      paintBot(identity, state, tick, { calm, reducedMotion: this.isStill, buildStep })
    );
  }

  /** why: snapping keeps the pixel art's edges hard while it moves. */
  private snap(value: number): number {
    return round(value * this.dpr) / this.dpr;
  }

  private stamp(image: HTMLCanvasElement, x: number, y: number, pixel: number, alpha = 1): void {
    const w = image.width * pixel;
    const h = image.height * pixel;
    this.ctx.globalAlpha = alpha;
    this.ctx.drawImage(image, this.snap(x - w / 2), this.snap(y - h / 2), w, h);
  }

  private dot(x: number, y: number, size: number, color: string, alpha = 1): void {
    this.ctx.globalAlpha = alpha;
    this.ctx.fillStyle = color;
    this.ctx.fillRect(this.snap(x - size / 2), this.snap(y - size / 2), size, size);
  }

  private pixelCircle(x: number, y: number, radius: number, color: string, alpha: number): void {
    const size = 1;
    const steps = ceil((radius * 4.8) / size);
    let last = '';
    for (let i = 0; i < steps; i++) {
      const angle = (i / steps) * TAU;
      const u = round((cos(angle) * radius) / size) * size;
      const v = round((sin(angle) * radius) / size) * size;
      const key = `${u},${v}`;
      if (key !== last) this.dot(x + u, y + v, size, color, alpha);
      last = key;
    }
  }

  private paint(): void {
    const { ctx, scenery, stage } = this;
    if (!scenery) return;
    ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    ctx.imageSmoothingEnabled = false;
    this.paintSky();
    if (!this.view.isQuiet) {
      this.stamp(scenery.floor, stage.centerX, stage.centerY, (stage.radius * FLOOR_REACH) / FLOOR_HALF);
    }
    this.paintOrbits();
    this.paintShadows();

    const layers: { depth: number; draw: Draw }[] = [];
    const add = (depth: number, draw: Draw) => layers.push({ depth, draw });
    if (!this.view.isQuiet) this.addRocks(add);
    for (const planet of this.planets) this.addPlanet(planet, add);
    const slots = this.slotsByBot();
    for (const bot of this.bots) this.addBot(bot, slots.get(bot) ?? 0, add);
    add(0, () => this.paintRogerSprite());
    layers.sort((a, b) => a.depth - b.depth);
    for (const layer of layers) layer.draw();

    for (const spark of this.sparks) {
      const fade = ceil((1 - spark.age / spark.life) * 4) / 4;
      this.dot(spark.x, spark.y, max(1.5, spark.size * 2.2 * stage.unit * fade), spark.color, fade);
    }
    ctx.globalAlpha = 1;
    this.placeHit(ROGER_HIT, stage.centerX, stage.centerY, 84 * stage.unit, 250);
  }

  private paintSky(): void {
    const { ctx, scenery, stage, parallax, width, height } = this;
    if (!scenery) return;
    ctx.globalAlpha = 1;
    ctx.fillStyle = scenery.sky;
    ctx.fillRect(0, 0, width, height);
    if (this.view.isQuiet) return;
    this.stamp(
      scenery.haze,
      stage.centerX - parallax.x * 5,
      stage.centerY - parallax.y * 4,
      max((width + 40) / HAZE_WIDTH, (height + 40) / HAZE_HEIGHT)
    );
    for (const star of this.stars) {
      const isTwinkling = star.tone > 0.9 && !this.isStill;
      if (isTwinkling && sin(this.time * 2 + star.tone * 99) > 0.5) continue;
      const shift = [7, 12, 20][star.layer];
      const size = star.layer === 2 ? 3 : 2;
      const x = star.x * (width + 40) - 20 - parallax.x * shift;
      const y = star.y * (height + 40) - 20 - parallax.y * shift * 0.7;
      const color = scenery.light
        ? '#a9b0c4'
        : star.tone < 0.14
          ? '#ead292'
          : ['#4b5063', '#7c8296', '#c6cbdb'][star.layer];
      this.dot(x, y, size, color);
      if (star.layer !== 2 || star.tone <= 0.7) continue;
      for (const [dx, dy] of [[-size, 0], [size, 0], [0, -size], [0, size]]) {
        this.dot(x + dx, y + dy, size, color, 0.35);
      }
    }
  }

  private paintOrbits(): void {
    const { stage, scenery } = this;
    const { isQuiet } = this.view;
    const [gap, size] = isQuiet ? [7, 1.5] : [9, 2];
    for (const planet of this.planets) {
      const reach = planet.ring * stage.radius;
      const count = round((reach * TAU) / gap);
      const color = mixHex(
        scenery?.light ? '#9aa2b8' : '#3f4558',
        planet.art.palette[0],
        round(planet.hot * 8) / 10
      );
      for (let i = 0; i < count; i++) {
        const angle = this.orbitAngle((i / count) * TAU);
        const strength = isQuiet
          ? 0.3 + planet.hot * 0.6
          : 0.55 + sin(angle) * 0.3 + planet.hot * 0.15;
        const alpha = strength * min(1, planet.size * 2);
        this.dot(
          stage.centerX + cos(angle) * reach,
          stage.centerY + sin(angle) * reach * ORBIT_TILT,
          size,
          color,
          alpha
        );
      }
    }
  }

  private paintShadows(): void {
    const { stage, scenery, shadow } = this;
    const { centerX, centerY, unit } = stage;
    this.stamp(shadow, centerX + 2 * unit, centerY + 31 * unit, 3.6 * unit, scenery?.light ? 0.4 : 1);
    for (const planet of this.planets) {
      this.stamp(
        shadow,
        planet.at.x + (planet.at.x - centerX) * 0.05 * (1 - planet.focus),
        planet.at.y + planet.radius * 1.12,
        (planet.radius * 2.3) / shadow.width,
        (scenery?.light ? 0.34 : 1) * (1 - planet.dim * 0.5)
      );
    }
  }

  private addRocks(add: (depth: number, draw: Draw) => void): void {
    const { stage, scenery, view } = this;
    if (!scenery) return;
    const alpha = view.focusedPlanetId ? 0.4 : 0.85;
    for (const rock of this.rocks) {
      const angle = rock.angle + this.time * 0.0015 + this.turn;
      const near = sin(angle) * rock.ring;
      add(near, () =>
        this.stamp(
          scenery.rocks[rock.kind],
          stage.centerX + cos(angle) * rock.ring * stage.radius,
          stage.centerY + near * stage.radius * ORBIT_TILT + rock.drop,
          (1 + near * 0.24) * rock.scale * 2.3 * stage.unit,
          alpha
        )
      );
    }
  }

  private addPlanet(planet: PlanetBody, add: (depth: number, draw: Draw) => void): void {
    const { at, rings, canvas } = planet;
    const pixel = PLANET_PIXEL * this.stage.unit * at.scale;
    const alpha = 1 - planet.dim * DIMMED;
    add(at.depth, () => {
      if (rings) this.stamp(rings.back, at.x, at.y, pixel, alpha);
      this.stamp(canvas, at.x, at.y, pixel, alpha);
      if (rings) this.stamp(rings.front, at.x, at.y, pixel, alpha);
    });
    const key = planetHit(planet.plan.id);
    this.placeHit(key, at.x, at.y, planet.radius * 2 + 8, 200 + at.depth * 20);
    this.hits.get(key)?.classList.toggle('muted', planet.dim > 0.5);
  }

  private addBot(bot: BotBody, slot: number, add: (depth: number, draw: Draw) => void): void {
    const { at, plan, identity } = bot;
    const key = botHit(plan.taskId);
    const isAway = this.isTuckedAway(bot);
    this.hits.get(key)?.classList.toggle('tucked', isAway);
    if (isAway) return;
    const pixel = this.pixelOf(bot);
    const isSettled = bot.flight >= 1 && bot.forge <= 0;
    const isHovered = this.view.hoveredTaskId === plan.taskId;
    const isLit = isHovered || this.view.selectedTaskId === plan.taskId;
    const look = botHoverLook(plan.pose, plan.mood, isLit, this.hostOf(bot).dim, isSettled, bot.hot);

    if (isSettled && plan.pose === 'orbit') this.addTrail(bot, slot, look.alpha, pixel, add);

    const isForging = bot.forge > 0;
    const buildStep = isForging
      ? clamp(floor((1 - max(0, bot.forge) / FORGE_SECONDS) * 16), 0, 15)
      : undefined;
    const state = orbitBotFaceState(plan, look.colorMood, {
      forging: isForging,
      goingHome: bot.goingHome
    });
    const isWaiting = plan.pose === 'park';
    const isHopping =
      !this.isStill &&
      !isForging &&
      !bot.goingHome &&
      plan.pose !== 'orbit' &&
      !isWaiting &&
      plan.mood === 'awake';
    const hop = isHopping ? round(sin(this.time * 0.45 + bot.phase) * 0.6) * pixel * 0.5 : 0;
    const image = this.botSprite(identity, state, this.beatTick, look.calm, buildStep);
    add(at.depth, () => {
      if (isSettled && plan.pose === 'stand') {
        this.stamp(this.shadow, at.x, at.y + 7 * pixel, pixel * 0.42, 0.5 * look.alpha);
      }
      this.stamp(image, at.x, at.y + hop, pixel * (1 + bot.hot * 0.14), look.botAlpha);
    });
    if (plan.sign && isSettled) {
      const sign = plan.sign;
      add(at.depth + 0.01, () => this.paintBotSign(bot, sign, pixel, look.alpha, look.signAlpha));
    }

    this.placeHit(key, at.x, at.y, 15 * pixel, isHovered ? 1050 : 500 + at.depth * 20);
    this.hits.get(key)?.classList.toggle('hovered', isHovered);
  }

  private addTrail(
    bot: BotBody,
    slot: number,
    alpha: number,
    pixel: number,
    add: (depth: number, draw: Draw) => void
  ): void {
    const { palette } = bot.identity;
    if (bot.hot > 0.2) {
      for (let i = 0; i < 48; i++) {
        const p = this.lapPoint(bot, slot, (i / 48) * TAU);
        add(p.depth - 0.001, () => this.dot(p.x, p.y, 2, palette.B, 0.55));
      }
    }
    if (this.view.isQuiet) return;
    const angle = this.lapAngle(bot);
    for (let i = 1; i < 9; i++) {
      const p = this.lapPoint(bot, slot, angle - 0.2 - i * 0.13);
      const size = max(1.5, round(pixel * (1.5 - i * 0.12)));
      const color = i < 4 ? palette.B : palette.M;
      add(p.depth - 0.001, () => this.dot(p.x, p.y, size, color, alpha * (1 - i * 0.09)));
    }
  }

  private paintBotSign(
    bot: BotBody,
    sign: OrbitSign,
    pixel: number,
    alpha: number,
    signAlpha: number
  ): void {
    const { at } = bot;
    const image = this.sprite(`sign:${sign}`, () => paintSign(sign));
    if (!this.view.focusedPlanetId && !this.view.isQuiet && !this.isStill) {
      const wave = (this.time * 0.05 + bot.phase) % 1;
      this.pixelCircle(
        at.x,
        at.y,
        (9 + floor(wave * 4) * 1.5) * pixel,
        signColor(sign),
        (1 - wave) * lerp(0.24, 0.45, bot.hot) * alpha
      );
    }
    if (sign === 'review') {
      const flutter = this.isStill ? 0 : round(sin(this.time * 0.35) * 0.7) * pixel * 0.35;
      this.stamp(image, at.x + 11 * pixel, at.y - 6 * pixel + flutter, pixel * 0.82, signAlpha);
      return;
    }
    this.stamp(image, at.x, at.y - (8.5 + image.height * 0.46) * pixel - bot.hot * 2, pixel * 0.82, signAlpha);
  }

  private paintRogerSprite(): void {
    const { centerX, centerY, unit } = this.stage;
    const bob = this.isStill ? 0 : round(sin(this.time * 0.2) * 1.2);
    let rogerState: RobotFaceState = 'idle';
    let rogerTick = this.beatTick;
    if (this.rogerNodStartMs !== null) {
      const nodStep = max(0, floor((this.lastMs - this.rogerNodStartMs) / ROBOT_TICK_MS));
      if (nodStep < ROGER_NOD_TICKS) {
        rogerState = 'roger_that';
        rogerTick = nodStep;
      } else {
        this.rogerNodStartMs = null;
      }
    }
    const key = `roger:${robotFrameKey('roger', rogerState, rogerTick, {
      reducedMotion: this.isStill,
      offsetY: -1
    })}`;
    const roger = this.sprite(key, () => paintRoger(rogerState, rogerTick, this.isStill));
    this.stamp(roger, centerX, centerY + bob, ROGER_PIXEL * unit * (1 + this.flare * 0.06));
    if (!this.view.hasReply) return;
    const reply = this.sprite('sign:reply', () => paintSign('reply'));
    this.stamp(reply, centerX + 36 * unit, centerY - 40 * unit + bob, 2.5 * unit);
  }

  private placeHit(key: string, x: number, y: number, size: number, layer: number): void {
    const el = this.hits.get(key);
    if (!el) return;
    const s = max(28, round(size));
    const tipRoom = min(120, this.width / 2);
    el.style.width = `${s}px`;
    el.style.height = `${s}px`;
    el.style.transform = `translate(${(x - s / 2).toFixed(1)}px, ${(y - s / 2).toFixed(1)}px)`;
    el.style.zIndex = String(round(layer));
    el.style.setProperty('--tip-shift', `${round(clamp(x, tipRoom, this.width - tipRoom) - x)}px`);
  }
}

