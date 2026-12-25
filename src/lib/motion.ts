import type { MouseEvent } from 'react';

export const SPRING_SNAPPY = {
  type: 'spring' as const,
  stiffness: 460,
  damping: 34,
  mass: 0.78,
};

export const SPRING_SMOOTH = {
  type: 'spring' as const,
  stiffness: 340,
  damping: 30,
  mass: 0.88,
};

export const SPRING_GENTLE = {
  type: 'spring' as const,
  stiffness: 270,
  damping: 28,
  mass: 0.96,
};

export const EASE_OUT_EXPO = [0.22, 1, 0.36, 1] as const;

export function handleGlassSpotlightMove(e: MouseEvent<HTMLElement>): void {
  const el = e.currentTarget;
  const rect = el.getBoundingClientRect();
  const x = e.clientX - rect.left;
  const y = e.clientY - rect.top;
  el.style.setProperty('--mx', `${x}px`);
  el.style.setProperty('--my', `${y}px`);
}
