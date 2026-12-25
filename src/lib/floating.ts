/**
 * Shared floating-popover positioning helper with automatic vertical flip and
 * horizontal viewport clamping.
 */

export type FloatingPlacement = 'top' | 'bottom';
export type FloatingAlign = 'start' | 'center' | 'end';

export interface FloatingAnchorRect {
  top: number;
  bottom: number;
  left: number;
  right: number;
  width?: number;
  height?: number;
}

export interface FloatingPanelSize {
  width: number;
  height: number;
}

export interface FloatingPositionOptions {
  placement?: FloatingPlacement;
  align?: FloatingAlign;
  offset?: number;
  padding?: number;
  /** Optional viewport override (defaults to `window.innerWidth` / `window.innerHeight`). */
  viewport?: { width: number; height: number };
}

export interface FloatingPositionResult {
  top: number;
  left: number;
  maxHeight: number;
  placement: FloatingPlacement;
}

const DEFAULT_OFFSET = 6;
const DEFAULT_PADDING = 8;
const FALLBACK_VIEWPORT = { width: 1280, height: 800 };

export function computeFloatingPosition(
  anchorRect: FloatingAnchorRect,
  panelSize: FloatingPanelSize,
  opts: FloatingPositionOptions = {}
): FloatingPositionResult {
  const preferredPlacement: FloatingPlacement = opts.placement ?? 'bottom';
  const align: FloatingAlign = opts.align ?? 'start';
  const offset = opts.offset ?? DEFAULT_OFFSET;
  const padding = opts.padding ?? DEFAULT_PADDING;

  const viewportWidth =
    opts.viewport?.width ??
    (typeof window !== 'undefined' ? window.innerWidth : FALLBACK_VIEWPORT.width);
  const viewportHeight =
    opts.viewport?.height ??
    (typeof window !== 'undefined' ? window.innerHeight : FALLBACK_VIEWPORT.height);

  const spaceBelow = Math.max(0, viewportHeight - anchorRect.bottom - offset - padding);
  const spaceAbove = Math.max(0, anchorRect.top - offset - padding);

  let placement: FloatingPlacement = preferredPlacement;
  if (preferredPlacement === 'bottom') {
    if (spaceBelow < panelSize.height && spaceAbove > spaceBelow) {
      placement = 'top';
    }
  } else {
    if (spaceAbove < panelSize.height && spaceBelow > spaceAbove) {
      placement = 'bottom';
    }
  }

  const availableHeight = placement === 'bottom' ? spaceBelow : spaceAbove;
  const maxHeight = Math.max(0, Math.floor(availableHeight));
  const renderedHeight = Math.min(panelSize.height, maxHeight);

  let top: number;
  if (placement === 'bottom') {
    const rawTop = anchorRect.bottom + offset;
    const maxTop = Math.max(padding, viewportHeight - padding - renderedHeight);
    top = Math.max(padding, Math.min(rawTop, maxTop));
  } else {
    const rawTop = anchorRect.top - offset - renderedHeight;
    top = Math.max(padding, Math.min(rawTop, Math.max(padding, viewportHeight - padding - renderedHeight)));
  }

  const rawLeft =
    align === 'end'
      ? anchorRect.right - panelSize.width
      : align === 'center'
        ? (anchorRect.left + anchorRect.right - panelSize.width) / 2
        : anchorRect.left;
  const maxLeft = Math.max(padding, viewportWidth - padding - panelSize.width);
  const left = Math.max(padding, Math.min(rawLeft, maxLeft));

  return {
    top: Math.round(top),
    left: Math.round(left),
    maxHeight,
    placement
  };
}
