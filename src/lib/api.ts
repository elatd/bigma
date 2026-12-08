// The one place the UI talks to the Rust side. In a plain browser (design
// work, screenshots) it falls back to a simulated backend.
import type { AppSnapshot, ImportResult, LinkResult, Progress, RunOutcome, ScanProgress, User } from './types';

export type EventName = 'scan-progress' | 'scan-done' | 'archive-progress' | 'archive-done' | 'state';
export interface EventPayloads {
  'scan-progress': ScanProgress;
  'scan-done': boolean;
  'archive-progress': Progress;
  'archive-done': RunOutcome | null;
  state: null;
}

export interface Api {
  getState(): Promise<AppSnapshot>;
  connect(token: string): Promise<User>;
  disconnect(): Promise<void>;
  addLinks(text: string): Promise<LinkResult[]>;
  removeSource(id: string): Promise<void>;
  chooseDestination(): Promise<string | null>;
  setDestination(path: string): Promise<AppSnapshot>;
  setOptions(o: { deep?: boolean; excluded?: string[] }): Promise<void>;
  startScan(): Promise<void>;
  startArchive(req?: { rescan?: boolean; only?: string[] }): Promise<void>;
  pause(): Promise<void>;
  retryFailed(): Promise<void>;
  openArchive(): Promise<void>;
  revealArchive(sub?: string): Promise<void>;
  openFigma(url: string): Promise<void>;
  importNative(paths: string[]): Promise<ImportResult[]>;
  pickNativeFiles(): Promise<ImportResult[]>;
  on<E extends EventName>(event: E, cb: (payload: EventPayloads[E]) => void): Promise<() => void>;
  onDrop(cb: (paths: string[]) => void): Promise<() => void>;
  fileSrc(path: string): string;
}

export const inTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

async function tauriApi(): Promise<Api> {
  const { invoke, convertFileSrc } = await import('@tauri-apps/api/core');
  const { listen } = await import('@tauri-apps/api/event');
  const { getCurrentWebview } = await import('@tauri-apps/api/webview');
  return {
    getState: () => invoke('get_state'),
    connect: (token) => invoke('connect', { token }),
    disconnect: () => invoke('disconnect'),
    addLinks: (text) => invoke('add_links', { text }),
    removeSource: (id) => invoke('remove_source', { id }),
    chooseDestination: () => invoke('choose_destination'),
    setDestination: (path) => invoke('set_destination', { path }),
    setOptions: (o) => invoke('set_options', { deep: o.deep ?? null, excluded: o.excluded ?? null }),
    startScan: () => invoke('start_scan'),
    startArchive: (req) => invoke('start_archive', { request: req ?? null }),
    pause: () => invoke('pause'),
    retryFailed: () => invoke('retry_failed'),
    openArchive: () => invoke('open_archive'),
    revealArchive: (sub) => invoke('reveal_archive', { sub: sub ?? null }),
    openFigma: (url) => invoke('open_figma', { url }),
    importNative: (paths) => invoke('import_native', { paths }),
    pickNativeFiles: () => invoke('pick_native_files'),
    on: async (event, cb) => listen(`bigma://${event}`, (e) => cb(e.payload as never)),
    onDrop: async (cb) =>
      getCurrentWebview().onDragDropEvent((e) => {
        if (e.payload.type === 'drop') cb(e.payload.paths);
      }),
    fileSrc: (p) => convertFileSrc(p),
  };
}

let apiPromise: Promise<Api> | null = null;
export function getApi(): Promise<Api> {
  if (!apiPromise) apiPromise = inTauri ? tauriApi() : Promise.reject(new Error('Bigma runs inside its desktop app. Start it with: npm run tauri dev'));
  return apiPromise;
}
