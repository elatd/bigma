// Mirrors the JSON the Rust side sends (see src-tauri/src/main.rs, bigma-core).

export interface User {
  id: string;
  handle: string;
  email?: string | null;
  img_url?: string | null;
}

export interface SourceView {
  id: string;
  kind: 'team' | 'folder' | 'file';
  name: string;
  url: string;
}

export interface ScanStep {
  id: string;
  label: string;
  status: 'running' | 'done' | 'error';
  detail?: string;
  files: number;
}

export interface ScanProgress {
  steps: ScanStep[];
  teams: number;
  folders: number;
  files: number;
  thumbnails?: string[];
}

export interface ScanProblem {
  source: string;
  title: string;
  detail: string;
}

export interface TreeFile {
  key: string;
  name: string;
  lastModified?: string | null;
  thumbnailUrl?: string | null;
  state: 'new' | 'changed' | 'unchanged';
}

export interface TreeGroup {
  id: string;
  title: string;
  subtitle: string;
  files: TreeFile[];
  archivedBytes: number;
  completeFiles: number;
}

export interface ScanView {
  scannedAt: string;
  teams: number;
  folders: number;
  files: number;
  branches: number;
  newFiles: number;
  changedFiles: number;
  unchangedFiles: number;
  estimateMinutes: number;
  problems: ScanProblem[];
  groups: TreeGroup[];
  thumbnails: string[];
}

export interface CurrentFile {
  key: string;
  name: string;
  pathLabel: string;
  step: string;
  thumbnailUrl?: string;
  startedMs: number;
}

export interface RecentFile {
  key: string;
  name: string;
  pathLabel: string;
  status: 'complete' | 'partial' | 'failed' | 'pending';
  cover?: string;
  screens: number;
  unchanged: boolean;
}

export interface Progress {
  phase: 'preparing' | 'archiving' | 'finishing' | 'verifying' | 'done';
  filesTotal: number;
  filesDone: number;
  filesComplete: number;
  filesPartial: number;
  filesFailed: number;
  filesUnchanged: number;
  screensFound: number;
  screensDone: number;
  imagesDone: number;
  bytesWritten: number;
  percent: number;
  current: CurrentFile[];
  recent: RecentFile[];
  waiting?: { reason: string; untilMs: number };
  etaSecs?: number;
  startedAtMs: number;
  message?: string;
}

export type Severity = 'info' | 'warning' | 'error';

export interface Issue {
  step: string;
  severity: Severity;
  code: string;
  title: string;
  detail: string;
  at: string;
  retryable: boolean;
}

export interface VerificationRecord {
  status: 'verified' | 'problems';
  at: string;
  filesChecked: number;
  itemsChecked: number;
  problems: number;
  details: { fileKey: string; fileName: string; path: string; problem: string }[];
}

export interface Totals {
  files: number;
  complete: number;
  partial: number;
  failed: number;
  pending: number;
  removed: number;
  documents: number;
  pages: number;
  screens: number;
  svgs: number;
  pdfs: number;
  images: number;
  comments: number;
  versions: number;
  branches: number;
  nativeSaved: number;
  bytes: number;
}

export interface FileIssues {
  key: string;
  name: string;
  path: string;
  status: 'complete' | 'partial' | 'failed' | 'pending';
  url?: string | null;
  issues: Issue[];
}

export interface NativeItem {
  key: string;
  name: string;
  path: string;
  url?: string | null;
  ext: string;
  saved: boolean;
}

export interface ArchiveView {
  root: string;
  prettyRoot: string;
  lastSuccessfulArchiveAt?: string | null;
  verification?: VerificationRecord | null;
  totals: Totals;
  problems: FileIssues[];
  notes: Issue[];
  native: NativeItem[];
  recentCovers: string[];
  runInterrupted: boolean;
  pausedByUser: boolean;
}

export interface RunSummary {
  filesFound: number;
  complete: number;
  partial: number;
  failed: number;
  unchanged: number;
  removed: number;
  verified: boolean;
  bytes: number;
  screens: number;
}

export type RunOutcome =
  | { kind: 'finished'; summary: RunSummary }
  | { kind: 'paused' }
  | { kind: 'needsReconnect'; message: string }
  | { kind: 'diskFull'; message: string }
  | { kind: 'failed'; message: string };

export interface AppSnapshot {
  version: string;
  connected: boolean;
  user?: User | null;
  destination: string;
  prettyDestination: string;
  defaultDestination: string;
  hasChosenDestination: boolean;
  sources: SourceView[];
  deep: boolean;
  excluded: string[];
  running?: 'scan' | 'archive' | null;
  progress?: Progress | null;
  scanProgress?: ScanProgress | null;
  scan?: ScanView | null;
  archive?: ArchiveView | null;
  outcome?: RunOutcome | null;
}

export interface LinkResult {
  input: string;
  ok: boolean;
  kind?: 'team' | 'folder' | 'file' | null;
  name?: string | null;
  message: string;
}

export interface ImportResult {
  path: string;
  ok: boolean;
  fileKey?: string | null;
  fileName?: string | null;
  storedAs?: string | null;
  message: string;
}
