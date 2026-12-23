import { prefersReducedMotion } from './stickToBottom';

/** Duration for JS-driven motion (Svelte transitions, WAAPI); collapses to 0 under reduced motion. */
export const ms = (n: number): number => (prefersReducedMotion() ? 0 : n);
