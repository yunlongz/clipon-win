export type ClipKind = "text" | "code" | "link" | "color" | "image" | "files";

export interface ColorFormats {
  hex: string;
  rgb: string;
  hsl: string;
  r: number;
  g: number;
  b: number;
  a: number;
}

export interface FileEntryInfo {
  path: string;
  name: string;
  isDir: boolean;
  sizeBytes: number;
  exists: boolean;
}

export interface ClipItem {
  id: string;
  kind: ClipKind;
  content: string;
  preview: string;
  htmlContent?: string | null;
  codeLanguage?: string | null;
  urlDomain?: string | null;
  colorInfo?: ColorFormats | null;
  imageWidth?: number | null;
  imageHeight?: number | null;
  imageSizeBytes?: number | null;
  thumbnailDataUrl?: string | null;
  files?: FileEntryInfo[] | null;
  sourceApp: string;
  sourceTitle: string;
  contentHash: string;
  charCount: number;
  isPinned: boolean;
  copyCount: number;
  createdAt: number;
  updatedAt: number;
}

export interface SnippetItem {
  id: string;
  title: string;
  category: string;
  alias: string;
  content: string;
  useCount: number;
  createdAt: number;
  updatedAt: number;
}

export type RuleKind = "app_process" | "content_regex";

export interface ExclusionRule {
  id: string;
  name: string;
  ruleKind: RuleKind;
  pattern: string;
  enabled: boolean;
  isBuiltin: boolean;
}

export type StackOrder = "fifo" | "lifo";

export interface StackEntry {
  entryId: string;
  clipId: string;
  kind: ClipKind;
  preview: string;
  content: string;
  addedAt: number;
}

export interface StackState {
  collectMode: boolean;
  order: StackOrder;
  items: StackEntry[];
}

export interface AppSettings {
  shortcutToggle: string;
  shortcutStackPaste: string;
  holdCtrlVEnabled: boolean;
  holdCtrlVMs: number;
  releaseCtrlToPaste: boolean;
  doubleCtrlEnabled: boolean;
  captureOnStartup: boolean;
  monitoringEnabled: boolean;
  honorWindowsPrivacyFlags: boolean;
  maxHistoryItems: number;
  retentionDays: number;
  autoPasteOnSelect: boolean;
  theme: "dark" | "light";
  syncFolderPath: string;
  autoSyncPinned: boolean;
  lastSyncedAt?: number | null;
}

export interface VaultStats {
  totalClips: number;
  pinnedClips: number;
  snippetsCount: number;
  encryptedBlobsCount: number;
  encryptionAlgorithm: string;
  keyProtection: string;
}

export interface SyncResult {
  syncedPinnedCount: number;
  syncedSnippetsCount: number;
  importedNewCount: number;
  vaultFilePath: string;
  syncedAt: number;
}

export type ActiveTab = "history" | "stack" | "snippets" | "settings";
export type CategoryFilter =
  | "all"
  | "pinned"
  | "text"
  | "code"
  | "link"
  | "color"
  | "image"
  | "files";
