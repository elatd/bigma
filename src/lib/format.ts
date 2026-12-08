export function bytes(n: number | undefined | null): string {
  let v = n ?? 0;
  if (v < 1000) return `${v} bytes`;
  const units = ['KB', 'MB', 'GB', 'TB'];
  let i = -1;
  do {
    v /= 1000;
    i++;
  } while (v >= 1000 && i < units.length - 1);
  return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`;
}

export const num = (n: number | undefined | null) => (n ?? 0).toLocaleString();

export function plural(n: number, one: string, many = `${one}s`) {
  return `${num(n)} ${n === 1 ? one : many}`;
}

export function duration(secs: number | undefined | null): string {
  if (secs == null) return '';
  if (secs < 60) return 'Less than a minute';
  const m = Math.round(secs / 60);
  if (m < 60) return `About ${m} minute${m === 1 ? '' : 's'}`;
  const h = Math.floor(m / 60);
  const rm = m % 60;
  return `About ${h} hour${h === 1 ? '' : 's'}${rm >= 10 ? ` ${rm} min` : ''}`;
}

export function date(iso: string | undefined | null): string {
  if (!iso) return '';
  const d = new Date(iso);
  if (isNaN(d.getTime())) return '';
  return d.toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' });
}

export function ago(iso: string | undefined | null): string {
  if (!iso) return '';
  const s = (Date.now() - new Date(iso).getTime()) / 1000;
  if (s < 90) return 'just now';
  if (s < 3600) return `${Math.round(s / 60)} minutes ago`;
  if (s < 86400) return `${Math.round(s / 3600)} hours ago`;
  const d = Math.round(s / 86400);
  if (d < 30) return `${d} day${d === 1 ? '' : 's'} ago`;
  return date(iso);
}

export function countdown(untilMs: number, now: number): string {
  const s = Math.max(0, Math.round((untilMs - now) / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}
