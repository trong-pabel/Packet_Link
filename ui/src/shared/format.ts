import type { FileView, Transfer } from './types';

export function bytes(n: number, lang: string): string {
  const units = ['B', 'KB', 'MB', 'GB'];
  let i = 0;
  while (n >= 1000 && i < units.length - 1) {
    n /= 1000;
    i++;
  }
  return `${n.toLocaleString(lang, { maximumFractionDigits: i === 0 || n >= 100 ? 0 : 1 })} ${units[i]}`;
}

export function duration(s: number): string {
  s = Math.max(0, Math.round(s));
  const two = (n: number) => String(n).padStart(2, '0');
  const h = Math.floor(s / 3600);
  return h ? `${h}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`;
}

export const moved = (t: Transfer) => t.files.reduce((a: number, f: FileView) => a + f.done, 0);

/** Seconds left, or null while there is no speed to base it on. */
export function eta(t: Transfer): number | null {
  return t.speed > 0 ? (t.size - moved(t)) / t.speed : null;
}
