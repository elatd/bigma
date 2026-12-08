import { getApi, type Api } from './api';
import type { AppSnapshot, Progress, RunOutcome, ScanProgress } from './types';

export type View = 'loading' | 'welcome' | 'connect' | 'teams' | 'destination' | 'scan' | 'results' | 'archiving' | 'done';
export type Sheet = null | 'issues' | 'native' | 'settings' | 'select';

export const ui = $state({
  snap: null as AppSnapshot | null,
  view: 'loading' as View,
  sheet: null as Sheet,
  progress: null as Progress | null,
  scanProgress: null as ScanProgress | null,
  toast: null as { text: string; tone: 'ok' | 'warn' | 'bad' } | null,
  /** The token stopped working; connecting again resumes where we were. */
  reconnect: false,
  resuming: false,
  paused: false,
  error: null as string | null,
});

let api: Api | null = null;
export function A(): Api {
  if (!api) throw new Error('API not ready');
  return api;
}

let toastTimer: ReturnType<typeof setTimeout> | undefined;
export function toast(text: string, tone: 'ok' | 'warn' | 'bad' = 'ok') {
  ui.toast = { text, tone };
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (ui.toast = null), 5200);
}

export function decideView(s: AppSnapshot): View {
  if (!s.connected) return s.archive || s.sources.length ? 'connect' : 'welcome';
  if (s.running === 'scan') return 'scan';
  if (s.running === 'archive') return 'archiving';
  if (s.archive?.runInterrupted || s.archive?.pausedByUser) return 'archiving';
  if (s.archive?.lastSuccessfulArchiveAt) return 'done';
  if (!s.sources.length) return 'teams';
  if (!s.hasChosenDestination) return 'destination';
  if (s.scan) return 'results';
  return 'destination';
}

export async function refresh() {
  const s = await A().getState();
  ui.snap = s;
  if (s.running === 'archive' && s.progress) ui.progress = s.progress;
  if (s.running === 'scan' && s.scanProgress) ui.scanProgress = s.scanProgress;
  return s;
}

function handleOutcome(o: RunOutcome | null) {
  ui.resuming = false;
  if (!o) return;
  switch (o.kind) {
    case 'finished':
      ui.paused = false;
      ui.view = 'done';
      break;
    case 'paused':
      ui.paused = true;
      break;
    case 'needsReconnect':
      ui.reconnect = true;
      ui.view = 'connect';
      break;
    case 'diskFull':
      ui.paused = true;
      ui.error = 'Your disk is full. Free up some space, then choose Resume — nothing already saved is lost.';
      break;
    case 'failed':
      ui.paused = true;
      ui.error = o.message;
      break;
  }
}

export async function init() {
  api = await getApi();
  await api.on('scan-progress', (p) => (ui.scanProgress = p));
  await api.on('archive-progress', (p) => (ui.progress = p));
  await api.on('scan-done', async (ok) => {
    const s = await refresh();
    if (ui.view === 'scan') {
      if (ok) ui.view = 'results';
      else if (s.outcome?.kind === 'needsReconnect') handleOutcome(s.outcome);
      else {
        ui.view = 'results';
        if (s.outcome?.kind === 'failed') toast(s.outcome.message, 'bad');
      }
    }
  });
  await api.on('archive-done', async (o) => {
    await refresh();
    handleOutcome(o);
  });
  await api.on('state', () => void refresh());
  const s = await refresh();
  ui.view = decideView(s);
  if (s.outcome?.kind === 'needsReconnect') ui.reconnect = true;
  if (s.archive?.pausedByUser && !s.running) ui.paused = true;
  // Picking up an archive that was interrupted (app closed, crash, sleep).
  if (s.connected && s.archive?.runInterrupted && !s.running) {
    ui.resuming = true;
    await startArchive(true);
  }
}

export async function startScan() {
  ui.scanProgress = null;
  ui.error = null;
  ui.view = 'scan';
  try {
    await A().startScan();
  } catch (e) {
    toast(String(e), 'bad');
    ui.view = 'results';
  }
}

export async function startArchive(rescan = false, only?: string[]) {
  ui.error = null;
  ui.paused = false;
  ui.progress = ui.progress && rescan ? ui.progress : null;
  ui.view = 'archiving';
  try {
    await A().startArchive({ rescan, only });
    await refresh();
  } catch (e) {
    toast(String(e), 'bad');
  }
}

export async function pause() {
  await A().pause();
}
