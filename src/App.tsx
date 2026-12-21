import React, { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  BookMarked,
  Check,
  Code2,
  FileText,
  FolderOpen,
  Image as ImageIcon,
  Layers,
  Link2,
  Lock,
  Moon,
  Palette,
  Pause,
  Pin,
  Play,
  Plus,
  Search,
  Shield,
  Sun,
  X,
} from "lucide-react";
import type {
  ActiveTab,
  AppSettings,
  CategoryFilter,
  ClipItem,
  ClipKind,
  StackState,
} from "./types/clipon";
import { cliponApi, isTauriRuntime } from "./lib/api";
import { formatRelativeTime } from "./lib/formatters";
import { ClipInspector } from "./components/ClipInspector";
import { PasteStackView } from "./components/PasteStackView";
import { SnippetsView } from "./components/SnippetsView";
import { SettingsRulesView } from "./components/SettingsRulesView";

const DEFAULT_SETTINGS: AppSettings = {
  shortcutToggle: "Alt+Shift+V",
  shortcutStackPaste: "Alt+Shift+B",
  holdCtrlVEnabled: true,
  holdCtrlVMs: 240,
  releaseCtrlToPaste: false,
  doubleCtrlEnabled: false,
  captureOnStartup: true,
  monitoringEnabled: true,
  honorWindowsPrivacyFlags: true,
  maxHistoryItems: 1000,
  retentionDays: 30,
  autoPasteOnSelect: true,
  theme: "dark",
  syncFolderPath: "",
  autoSyncPinned: false,
  lastSyncedAt: null,
};

const CATEGORIES: { id: CategoryFilter; label: string }[] = [
  { id: "all", label: "全部" },
  { id: "pinned", label: "已固定" },
  { id: "text", label: "文本" },
  { id: "code", label: "代码" },
  { id: "link", label: "链接" },
  { id: "color", label: "颜色" },
  { id: "image", label: "图片" },
  { id: "files", label: "文件" },
];

function renderKindBadge(clip: ClipItem) {
  if (clip.kind === "color" && clip.colorInfo) {
    return (
      <span
        className="w-4 h-4 rounded border border-white/20 shrink-0 shadow-sm"
        style={{ backgroundColor: clip.colorInfo.hex }}
      />
    );
  }
  if (clip.kind === "image" && clip.thumbnailDataUrl) {
    return (
      <img
        src={clip.thumbnailDataUrl}
        alt=""
        className="w-6 h-6 rounded object-cover border border-[var(--border-subtle)] shrink-0"
      />
    );
  }
  const iconMap: Record<ClipKind, React.ReactNode> = {
    text: <FileText className="w-3.5 h-3.5 text-[var(--text-secondary)] shrink-0" />,
    code: <Code2 className="w-3.5 h-3.5 text-[var(--accent)] shrink-0" />,
    link: <Link2 className="w-3.5 h-3.5 text-sky-400 shrink-0" />,
    color: <Palette className="w-3.5 h-3.5 text-[var(--accent)] shrink-0" />,
    image: <ImageIcon className="w-3.5 h-3.5 text-emerald-400 shrink-0" />,
    files: <FolderOpen className="w-3.5 h-3.5 text-amber-400 shrink-0" />,
  };
  return iconMap[clip.kind];
}

interface ClipRowProps {
  clip: ClipItem;
  idx: number;
  isSelected: boolean;
  onHoverMove: (idx: number, clientX: number, clientY: number) => void;
  onPaste: (clip: ClipItem, plainTextOnly?: boolean) => void;
  onLockPreview: (idx: number) => void;
  onTogglePin: (clip: ClipItem) => void;
}

const ClipRow = React.memo<ClipRowProps>(
  ({ clip, idx, isSelected, onHoverMove, onPaste, onLockPreview, onTogglePin }) => (
    <button
      data-clip-idx={idx}
      onMouseMove={(e) => onHoverMove(idx, e.clientX, e.clientY)}
      onClick={(e) => onPaste(clip, e.shiftKey)}
      onContextMenu={(e) => {
        e.preventDefault();
        onLockPreview(idx);
      }}
      title="左键单击立即粘贴并关闭 · Shift+单击纯文本粘贴 · 右键仅固定预览"
      className={`group w-full text-left px-2.5 py-2 rounded-lg border transition flex items-start gap-2.5 ${
        isSelected
          ? "bg-[var(--accent-soft)] border-[var(--accent)]/45"
          : "bg-transparent border-transparent hover:bg-[var(--bg-hover)]"
      }`}
    >
      <div className="mt-0.5">{renderKindBadge(clip)}</div>

      <div className="flex-1 min-w-0">
        <div className="text-xs font-medium text-[var(--text-primary)] truncate">
          {clip.preview}
        </div>
        <div className="flex items-center gap-2 mt-1 text-[10.5px] text-[var(--text-muted)]">
          <span className="truncate max-w-[115px]">{clip.sourceApp}</span>
          <span>·</span>
          <span>{formatRelativeTime(clip.updatedAt)}</span>
          {clip.codeLanguage && (
            <span className="px-1 rounded bg-[var(--bg-elevated)] text-[var(--accent)] font-mono uppercase text-[9.5px]">
              {clip.codeLanguage}
            </span>
          )}
        </div>
      </div>

      <div className="flex flex-col items-end gap-1 shrink-0">
        <div className="flex items-center gap-1">
          <span
            role="button"
            tabIndex={-1}
            onClick={(e) => {
              e.stopPropagation();
              onTogglePin(clip);
            }}
            title={clip.isPinned ? "取消固定" : "固定条目 (Ctrl+P)"}
            className={`p-0.5 rounded transition ${
              clip.isPinned
                ? "text-[var(--accent)] opacity-100"
                : "text-[var(--text-muted)] opacity-0 group-hover:opacity-100 hover:text-[var(--text-primary)]"
            }`}
          >
            <Pin className={`w-3 h-3 ${clip.isPinned ? "fill-current" : ""}`} />
          </span>
          {idx < 9 && (
            <kbd className="text-[9.5px] font-mono px-1 rounded bg-[var(--bg-elevated)] text-[var(--text-muted)] border border-[var(--border-subtle)]">
              Alt+{idx + 1}
            </kbd>
          )}
        </div>
      </div>
    </button>
  )
);

export const App: React.FC = () => {
  const [activeTab, setActiveTab] = useState<ActiveTab>("history");
  const [category, setCategory] = useState<CategoryFilter>("all");
  const [search, setSearch] = useState("");
  const [clips, setClips] = useState<ClipItem[]>([]);
  const [selectedIndex, setSelectedIndex] = useState(0);
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [stack, setStack] = useState<StackState>({
    collectMode: false,
    order: "fifo",
    items: [],
  });
  const [toast, setToast] = useState<string | null>(null);
  const [showComposer, setShowComposer] = useState(false);
  const [composerText, setComposerText] = useState("");
  const [composerPin, setComposerPin] = useState(false);
  const [quickSelectMode, setQuickSelectMode] = useState(false);

  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const listContainerRef = useRef<HTMLDivElement | null>(null);
  const clipsRef = useRef<ClipItem[]>([]);
  const selectedIndexRef = useRef<number>(0);
  const quickSelectRef = useRef<boolean>(false);
  const searchRef = useRef<string>("");
  const categoryRef = useRef<CategoryFilter>("all");
  const lastPointerPosRef = useRef<{ x: number; y: number } | null>(null);
  const loadRequestIdRef = useRef<number>(0);

  useEffect(() => {
    if (isTauriRuntime()) {
      const prevent =
        activeTab === "settings" || activeTab === "snippets" || showComposer;
      cliponApi.setPreventBlurHide(prevent).catch(() => {});
    }
  }, [activeTab, showComposer]);

  useEffect(() => {
    clipsRef.current = clips;
  }, [clips]);

  useEffect(() => {
    searchRef.current = search;
  }, [search]);

  useEffect(() => {
    categoryRef.current = category;
  }, [category]);

  useEffect(() => {
    selectedIndexRef.current = selectedIndex;
  }, [selectedIndex]);

  useEffect(() => {
    quickSelectRef.current = quickSelectMode;
  }, [quickSelectMode]);

  const exitQuickSelect = useCallback(() => {
    if (quickSelectRef.current) {
      quickSelectRef.current = false;
      setQuickSelectMode(false);
      if (isTauriRuntime()) {
        cliponApi.cancelQuickSelect().catch(() => {});
      }
    }
  }, []);

  const notify = useCallback((msg: string) => {
    setToast(msg);
  }, []);

  useEffect(() => {
    if (!toast) return;
    const t = setTimeout(() => setToast(null), 2400);
    return () => clearTimeout(t);
  }, [toast]);

  const loadClips = useCallback(async (q: string, cat: CategoryFilter) => {
    if (!isTauriRuntime()) return;
    const reqId = ++loadRequestIdRef.current;
    try {
      const list = await cliponApi.getClips(q, cat, 300);
      // Discard stale out-of-order responses from earlier search keystrokes
      if (reqId !== loadRequestIdRef.current) return;
      clipsRef.current = list;
      setClips(list);
      if (!quickSelectRef.current) {
        setSelectedIndex((prev) => {
          const clamped = list.length === 0 ? 0 : Math.min(prev, list.length - 1);
          selectedIndexRef.current = clamped;
          return clamped;
        });
      }
    } catch (err) {
      console.error("Failed to fetch clips:", err);
    }
  }, []);

  useEffect(() => {
    loadClips(search, category);
  }, [search, category, loadClips]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    cliponApi.getAppSettings().then(setSettings).catch(() => {});
    cliponApi.getStackState().then(setStack).catch(() => {});

    const unlistenPromises = [
      listen("clips-updated", () => {
        loadClips(searchRef.current, categoryRef.current);
      }),
      listen<StackState>("stack-updated", (ev) => {
        setStack(ev.payload);
      }),
      listen<AppSettings>("settings-updated", (ev) => {
        setSettings(ev.payload);
      }),
      listen<{ clips: ClipItem[]; selectedIndex: number }>("quick-select-open", (ev) => {
        const payload = ev.payload;
        lastPointerPosRef.current = null;
        quickSelectRef.current = true;
        setQuickSelectMode(true);
        setActiveTab("history");
        searchRef.current = "";
        categoryRef.current = "all";
        setSearch("");
        setCategory("all");
        clipsRef.current = payload.clips || [];
        setClips(payload.clips || []);
        const idx = payload.selectedIndex ?? 0;
        selectedIndexRef.current = idx;
        setSelectedIndex(idx);
        searchInputRef.current?.blur();
      }),
      listen<boolean>("overlay-shown", (ev) => {
        const isQuick = ev.payload === true;
        lastPointerPosRef.current = null;
        quickSelectRef.current = isQuick;
        setQuickSelectMode(isQuick);
        setActiveTab("history");
        selectedIndexRef.current = 0;
        setSelectedIndex(0);
        if (!isQuick) {
          setTimeout(() => {
            searchInputRef.current?.focus();
            searchInputRef.current?.select();
          }, 25);
        }
      }),
      listen<number>("quick-select-index", (ev) => {
        const next = typeof ev.payload === "number" ? ev.payload : 0;
        lastPointerPosRef.current = null;
        selectedIndexRef.current = next;
        setSelectedIndex(next);
        requestAnimationFrame(() => {
          const row = listContainerRef.current?.querySelector(`[data-clip-idx="${next}"]`);
          row?.scrollIntoView({ block: "nearest" });
        });
      }),
      listen("quick-select-stay-open", () => {
        quickSelectRef.current = false;
        setQuickSelectMode(false);
      }),
      listen("quick-select-cancel", () => {
        quickSelectRef.current = false;
        setQuickSelectMode(false);
      }),
    ];

    return () => {
      unlistenPromises.forEach((p) => p.then((fn) => fn()));
    };
  }, [loadClips, notify]);

  const selectedClip = clips[selectedIndex] || null;

  const handlePaste = useCallback(
    async (clip: ClipItem, plainTextOnly = false, overrideText?: string) => {
      try {
        await cliponApi.pasteClip(clip.id, plainTextOnly, overrideText);
      } catch (err) {
        notify(String(err));
      }
    },
    [notify]
  );

  const handleCopyOnly = useCallback(
    async (clip: ClipItem, plainTextOnly = false, overrideText?: string) => {
      try {
        await cliponApi.copyClipOnly(clip.id, plainTextOnly, overrideText);
        notify("已写入系统剪贴板");
      } catch (err) {
        notify(String(err));
      }
    },
    [notify]
  );

  const handleTogglePin = useCallback(
    async (clip: ClipItem) => {
      try {
        const updated = await cliponApi.togglePinClip(clip.id);
        notify(updated.isPinned ? "已固定保留（免于自动清理）" : "已取消固定");
        // Backend emits `clips-updated` to refresh list cleanly (avoid duplicate IPC round-trip)
      } catch (err) {
        notify(String(err));
      }
    },
    [notify]
  );

  const handlePushToStack = useCallback(
    async (clip: ClipItem) => {
      try {
        const st = await cliponApi.pushClipToStack(clip.id);
        setStack(st);
        notify(`已加入粘贴栈（当前共 ${st.items.length} 项）`);
      } catch (err) {
        notify(String(err));
      }
    },
    [notify]
  );

  const handleDeleteClip = useCallback(
    async (clip: ClipItem) => {
      try {
        await cliponApi.deleteClipItem(clip.id);
        notify("条目及密文已彻底删除");
      } catch (err) {
        notify(String(err));
      }
    },
    [notify]
  );

  const handleUpdateContent = useCallback(
    async (clip: ClipItem, newText: string) => {
      await cliponApi.updateClipContent(clip.id, newText);
    },
    []
  );

  const handleRowHoverMove = useCallback((idx: number, clientX: number, clientY: number) => {
    const prev = lastPointerPosRef.current;
    if (!prev) {
      lastPointerPosRef.current = { x: clientX, y: clientY };
      return;
    }
    if (Math.hypot(clientX - prev.x, clientY - prev.y) >= 4) {
      lastPointerPosRef.current = { x: clientX, y: clientY };
      if (selectedIndexRef.current !== idx) {
        selectedIndexRef.current = idx;
        setSelectedIndex(idx);
        if (isTauriRuntime()) {
          cliponApi.syncPickerIndex(idx).catch(() => {});
        }
      }
    }
  }, []);

  const handleLockPreview = useCallback(
    (idx: number) => {
      exitQuickSelect();
      selectedIndexRef.current = idx;
      setSelectedIndex(idx);
    },
    [exitQuickSelect]
  );

  const handleUpdateSettings = useCallback(async (next: AppSettings) => {
    setSettings(next);
    if (isTauriRuntime()) {
      const saved = await cliponApi.updateAppSettings(next);
      setSettings(saved);
    }
  }, []);

  const handleCreateManualClip = async () => {
    if (!composerText.trim()) return;
    try {
      await cliponApi.createManualClip(composerText, composerPin);
      setComposerText("");
      setComposerPin(false);
      setShowComposer(false);
      setSelectedIndex(0);
      notify("已新建并加密保存条目");
    } catch (err) {
      notify(String(err));
    }
  };

  // Global keyboard navigation inside overlay
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const targetTag = (e.target as HTMLElement | null)?.tagName;
      const inTextarea = targetTag === "TEXTAREA";

      if (e.key === "Escape") {
        if (showComposer) {
          setShowComposer(false);
          return;
        }
        if (search) {
          setSearch("");
          return;
        }
        if (isTauriRuntime()) {
          cliponApi.hideOverlay();
        }
        return;
      }

      // Ctrl+1..4 switch tabs
      if (e.ctrlKey && !e.shiftKey && !e.altKey) {
        if (e.key === "1") {
          e.preventDefault();
          setActiveTab("history");
          return;
        }
        if (e.key === "2") {
          e.preventDefault();
          setActiveTab("stack");
          return;
        }
        if (e.key === "3") {
          e.preventDefault();
          setActiveTab("snippets");
          return;
        }
        if (e.key === "4") {
          e.preventDefault();
          setActiveTab("settings");
          return;
        }
      }

      if (activeTab !== "history" || showComposer || inTextarea) return;

      // Alt+1..9 quick paste
      if (e.altKey && !e.ctrlKey && !e.shiftKey && e.key >= "1" && e.key <= "9") {
        const idx = Number(e.key) - 1;
        if (clips[idx]) {
          e.preventDefault();
          handlePaste(clips[idx], false);
        }
        return;
      }

      if (e.key === "ArrowDown") {
        e.preventDefault();
        setSelectedIndex((prev) => {
          const next = clips.length === 0 ? 0 : Math.min(prev + 1, clips.length - 1);
          selectedIndexRef.current = next;
          if (isTauriRuntime()) {
            cliponApi.syncPickerIndex(next).catch(() => {});
          }
          const row = listContainerRef.current?.querySelector(`[data-clip-idx="${next}"]`);
          row?.scrollIntoView({ block: "nearest" });
          return next;
        });
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        setSelectedIndex((prev) => {
          const next = Math.max(prev - 1, 0);
          selectedIndexRef.current = next;
          if (isTauriRuntime()) {
            cliponApi.syncPickerIndex(next).catch(() => {});
          }
          const row = listContainerRef.current?.querySelector(`[data-clip-idx="${next}"]`);
          row?.scrollIntoView({ block: "nearest" });
          return next;
        });
      } else if (e.key === "Enter" && selectedClip) {
        e.preventDefault();
        handlePaste(selectedClip, e.shiftKey);
      } else if (e.ctrlKey && e.key.toLowerCase() === "p" && selectedClip) {
        e.preventDefault();
        handleTogglePin(selectedClip);
      } else if (e.ctrlKey && e.key.toLowerCase() === "s" && selectedClip) {
        e.preventDefault();
        handlePushToStack(selectedClip);
      } else if (
        e.key === "Delete" &&
        selectedClip &&
        document.activeElement !== searchInputRef.current
      ) {
        e.preventDefault();
        handleDeleteClip(selectedClip);
      } else if (e.key === "/" && document.activeElement !== searchInputRef.current) {
        e.preventDefault();
        searchInputRef.current?.focus();
      }
    };

    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [
    activeTab,
    clips,
    handleDeleteClip,
    handlePaste,
    handlePushToStack,
    handleTogglePin,
    search,
    selectedClip,
    showComposer,
  ]);

  const startDragWindow = (e: React.MouseEvent) => {
    if ((e.target as HTMLElement).closest("button, input, select, a")) return;
    if (isTauriRuntime()) {
      getCurrentWindow().startDragging().catch(() => {});
    }
  };

  return (
    <div
      className={`w-full h-full ${
        settings.theme === "light" ? "theme-light" : ""
      }`}
    >
      <div className="w-full h-full bg-[var(--bg-shell)] text-[var(--text-primary)] border border-[var(--border-strong)] flex flex-col overflow-hidden">
        {/* Top Draggable Window Header */}
        <header
          onMouseDown={startDragWindow}
          className="h-11 px-4 border-b border-[var(--border-subtle)] flex items-center justify-between gap-3 shrink-0 cursor-default"
        >
          {/* Brand & Encryption Pill */}
          <div className="flex items-center gap-2.5">
            <div className="text-[15px] font-bold tracking-tight flex items-center">
              <span>clipon</span>
              <span className="text-[var(--accent)] text-lg leading-none">.</span>
            </div>

            <span className="inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10.5px] font-mono bg-[var(--bg-elevated)] text-[var(--text-secondary)] border border-[var(--border-subtle)]">
              <Lock className="w-2.5 h-2.5 text-emerald-400" />
              AES-256-GCM
            </span>

            <button
              onClick={() =>
                handleUpdateSettings({
                  ...settings,
                  monitoringEnabled: !settings.monitoringEnabled,
                })
              }
              className={`inline-flex items-center gap-1 px-2 py-0.5 rounded-full text-[10.5px] font-medium border transition ${
                settings.monitoringEnabled
                  ? "bg-emerald-500/10 text-emerald-400 border-emerald-500/25"
                  : "bg-amber-500/10 text-amber-400 border-amber-500/25"
              }`}
              title="点击暂停或恢复剪贴板实时记录"
            >
              {settings.monitoringEnabled ? (
                <>
                  <Play className="w-2.5 h-2.5 fill-current" />
                  <span>监听中</span>
                </>
              ) : (
                <>
                  <Pause className="w-2.5 h-2.5" />
                  <span>已暂停</span>
                </>
              )}
            </button>
          </div>

          {/* Primary Navigation Tabs */}
          <nav className="flex items-center gap-1 bg-[var(--bg-elevated)] p-0.5 rounded-lg border border-[var(--border-subtle)]">
            <button
              onClick={() => setActiveTab("history")}
              className={`px-2.5 py-1 rounded-md text-xs font-medium transition ${
                activeTab === "history"
                  ? "bg-[var(--bg-panel)] text-[var(--text-primary)] shadow-sm"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              历史检索
            </button>
            <button
              onClick={() => setActiveTab("stack")}
              className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md text-xs font-medium transition ${
                activeTab === "stack"
                  ? "bg-[var(--bg-panel)] text-[var(--text-primary)] shadow-sm"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              <Layers className="w-3 h-3" />
              <span>粘贴栈</span>
              {(stack.items.length > 0 || stack.collectMode) && (
                <span
                  className={`px-1.5 py-0.2 rounded-full text-[10px] font-mono ${
                    stack.collectMode
                      ? "bg-[var(--accent)] text-white"
                      : "bg-[var(--bg-hover)] text-[var(--text-primary)]"
                  }`}
                >
                  {stack.items.length}
                </span>
              )}
            </button>
            <button
              onClick={() => setActiveTab("snippets")}
              className={`inline-flex items-center gap-1 px-2.5 py-1 rounded-md text-xs font-medium transition ${
                activeTab === "snippets"
                  ? "bg-[var(--bg-panel)] text-[var(--text-primary)] shadow-sm"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              <BookMarked className="w-3 h-3" />
              <span>常用片段</span>
            </button>
            <button
              onClick={() => setActiveTab("settings")}
              className={`inline-flex items-center gap-1 px-2.5 py-1 rounded-md text-xs font-medium transition ${
                activeTab === "settings"
                  ? "bg-[var(--bg-panel)] text-[var(--text-primary)] shadow-sm"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
            >
              <Shield className="w-3 h-3" />
              <span>规则与安全</span>
            </button>
          </nav>

          {/* Right Window Controls */}
          <div className="flex items-center gap-1">
            <button
              onClick={() => {
                setActiveTab("history");
                setShowComposer((v) => !v);
              }}
              className="inline-flex items-center gap-1 px-2 py-1 rounded-md text-xs text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition"
              title="手动新建一条剪贴板记录"
            >
              <Plus className="w-3.5 h-3.5" />
              <span>新建</span>
            </button>

            <button
              onClick={() =>
                handleUpdateSettings({
                  ...settings,
                  theme: settings.theme === "dark" ? "light" : "dark",
                })
              }
              className="p-1.5 rounded-md text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition"
              title="切换深色 / 纸感浅色主题"
            >
              {settings.theme === "dark" ? (
                <Sun className="w-3.5 h-3.5" />
              ) : (
                <Moon className="w-3.5 h-3.5" />
              )}
            </button>

            <button
              onClick={() => isTauriRuntime() && cliponApi.hideOverlay()}
              className="p-1.5 rounded-md text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition"
              title="隐藏至系统托盘 (Esc)"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </header>

        {/* Quick Manual Clip Composer Drawer */}
        {showComposer && (
          <div className="px-4 py-3 border-b border-[var(--border-strong)] bg-[var(--bg-elevated)] space-y-2">
            <textarea
              rows={2}
              value={composerText}
              onChange={(e) => setComposerText(e.target.value)}
              placeholder="输入文本、代码、链接或 #HEX 颜色值，直接归档入加密剪贴板库…"
              className="w-full p-2.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)] select-text"
              autoFocus
            />
            <div className="flex items-center justify-between">
              <label className="inline-flex items-center gap-1.5 text-xs text-[var(--text-secondary)] cursor-pointer">
                <input
                  type="checkbox"
                  checked={composerPin}
                  onChange={(e) => setComposerPin(e.target.checked)}
                  className="accent-[var(--accent)]"
                />
                <span>创建后立即设为固定项 (Pinned)</span>
              </label>
              <div className="flex items-center gap-2">
                <button
                  onClick={() => setShowComposer(false)}
                  className="px-2.5 py-1 rounded text-xs text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
                >
                  取消
                </button>
                <button
                  onClick={handleCreateManualClip}
                  className="inline-flex items-center gap-1 px-3 py-1 rounded-md text-xs font-semibold bg-[var(--accent)] text-white"
                >
                  <Check className="w-3.5 h-3.5" />
                  加密归档
                </button>
              </div>
            </div>
          </div>
        )}

        {/* Quick-Select Mode Banner */}
        {quickSelectMode && activeTab === "history" && (
          <div className="px-4 py-1.5 bg-[var(--accent)]/15 border-b border-[var(--accent)]/35 flex items-center justify-between text-[11.5px] text-[var(--text-primary)]">
            <div className="flex items-center gap-2">
              <span className="inline-block w-2 h-2 rounded-full bg-[var(--accent)] animate-pulse" />
              <span className="font-semibold text-[var(--accent)]">极速选贴模式</span>
              <span className="text-[var(--text-secondary)]">
                继续点 <kbd className="keycap">V</kbd> 切换下一条（<kbd className="keycap">⇧V</kbd> 上一条）·{" "}
                {settings.releaseCtrlToPaste ? (
                  <strong className="text-[var(--text-primary)]">松开 Ctrl 立即粘贴</strong>
                ) : (
                  <strong className="text-[var(--text-primary)]">
                    单击条目或按 <kbd className="keycap">↵</kbd> 立即粘贴并关闭
                  </strong>
                )}{" "}
                · <kbd className="keycap">Esc</kbd> 取消
              </span>
            </div>
            <button
              onClick={exitQuickSelect}
              className="text-[11px] text-[var(--text-secondary)] hover:text-[var(--text-primary)] underline"
            >
              转为搜索模式
            </button>
          </div>
        )}

        {/* VIEW 1: HISTORY & SEARCH */}
        {activeTab === "history" && (
          <div className="flex-1 flex flex-col min-h-0">
            {/* Search & Category Filter Strip */}
            <div className="px-4 py-2.5 border-b border-[var(--border-subtle)] bg-[var(--bg-panel)] flex items-center gap-3">
              <div className="relative flex-1 max-w-sm">
                <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-3 top-1/2 -translate-y-1/2" />
                <input
                  ref={searchInputRef}
                  value={search}
                  onMouseDown={exitQuickSelect}
                  onChange={(e) => {
                    exitQuickSelect();
                    setSearch(e.target.value);
                    setSelectedIndex(0);
                  }}
                  placeholder="模糊搜索文本、代码、来源软件、链接或色值…"
                  className="w-full pl-8 pr-7 py-1.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)]"
                  autoFocus
                />
                {search && (
                  <button
                    onClick={() => setSearch("")}
                    className="absolute right-2 top-1/2 -translate-y-1/2 text-[var(--text-muted)] hover:text-[var(--text-primary)]"
                  >
                    <X className="w-3.5 h-3.5" />
                  </button>
                )}
              </div>

              <div className="flex items-center gap-1 overflow-x-auto">
                {CATEGORIES.map((cat) => (
                  <button
                    key={cat.id}
                    onClick={() => {
                      setCategory(cat.id);
                      setSelectedIndex(0);
                    }}
                    className={`px-2.5 py-1 rounded-md text-xs font-medium whitespace-nowrap transition ${
                      category === cat.id
                        ? "bg-[var(--accent)] text-white shadow-sm"
                        : "text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-elevated)]"
                    }`}
                  >
                    {cat.label}
                  </button>
                ))}
              </div>
            </div>

            {/* Split List + Rich Inspector */}
            <div className="flex-1 flex min-h-0">
              {/* Left Clip List */}
              <div
                ref={listContainerRef}
                className="w-[335px] shrink-0 border-r border-[var(--border-subtle)] overflow-y-auto p-2 space-y-1 bg-[var(--bg-shell)]/40"
              >
                {clips.length === 0 ? (
                  <div className="h-full flex flex-col items-center justify-center p-6 text-center text-xs text-[var(--text-muted)]">
                    <Search className="w-7 h-7 mb-2 opacity-30" />
                    <p>没有匹配的剪贴板记录</p>
                  </div>
                ) : (
                  clips.map((clip, idx) => (
                    <ClipRow
                      key={clip.id}
                      clip={clip}
                      idx={idx}
                      isSelected={idx === selectedIndex}
                      onHoverMove={handleRowHoverMove}
                      onPaste={handlePaste}
                      onLockPreview={handleLockPreview}
                      onTogglePin={handleTogglePin}
                    />
                  ))
                )}
              </div>

              {/* Right Rich Preview Inspector */}
              <ClipInspector
                clip={selectedClip}
                onPaste={handlePaste}
                onCopyOnly={handleCopyOnly}
                onTogglePin={handleTogglePin}
                onPushToStack={handlePushToStack}
                onDelete={handleDeleteClip}
                onUpdateContent={handleUpdateContent}
                onNotify={notify}
              />
            </div>
          </div>
        )}

        {/* VIEW 2: PASTE STACK */}
        {activeTab === "stack" && (
          <PasteStackView
            stack={stack}
            shortcutLabel={settings.shortcutStackPaste}
            onToggleCollect={async (enabled) => {
              const st = await cliponApi.setStackCollectMode(enabled);
              setStack(st);
              notify(enabled ? "已开启粘贴栈自动收集模式" : "已关闭自动收集模式");
            }}
            onChangeOrder={async (order) => {
              const st = await cliponApi.setStackOrder(order);
              setStack(st);
            }}
            onPopAndPaste={async () => {
              await cliponApi.pasteNextFromStack();
            }}
            onMergeAndPaste={async (sep, clr) => {
              await cliponApi.mergeAndPasteStack(sep, clr);
            }}
            onRemoveEntry={async (entryId) => {
              const st = await cliponApi.removeStackEntry(entryId);
              setStack(st);
            }}
            onClearStack={async () => {
              const st = await cliponApi.clearStack();
              setStack(st);
              notify("粘贴栈已清空");
            }}
          />
        )}

        {/* VIEW 3: SNIPPETS */}
        {activeTab === "snippets" && <SnippetsView onNotify={notify} />}

        {/* VIEW 4: RULES, SYNC & SETTINGS */}
        {activeTab === "settings" && (
          <SettingsRulesView
            settings={settings}
            onSettingsChange={handleUpdateSettings}
            onClearUnpinned={async () => {
              const count = await cliponApi.clearUnpinnedClips();
              notify(`已清理 ${count} 条未固定历史（固定项已保留）`);
            }}
            onNotify={notify}
          />
        )}

        {/* Bottom Global Shortcut Hint Footer */}
        <footer className="h-7 px-4 border-t border-[var(--border-subtle)] bg-[var(--bg-shell)] flex items-center justify-between text-[10.5px] text-[var(--text-muted)] shrink-0">
          <div className="flex items-center gap-3">
            <span>
              <kbd className="keycap">单击</kbd> / <kbd className="keycap">↵</kbd> 粘贴并关闭
            </span>
            <span>
              <kbd className="keycap">↑↓</kbd> / 悬停 预览
            </span>
            <span>
              <kbd className="keycap">⇧↵</kbd> 纯文本粘贴
            </span>
            <span>
              <kbd className="keycap">Ctrl+P</kbd> 固定
            </span>
            <span>
              <kbd className="keycap">Ctrl+S</kbd> 入粘贴栈
            </span>
          </div>
          <div className="flex items-center gap-3">
            {settings.holdCtrlVEnabled && (
              <span>
                长按呼出 <kbd className="keycap">Ctrl+V</kbd>
              </span>
            )}
            {settings.doubleCtrlEnabled && (
              <span>
                连按呼出 <kbd className="keycap">Ctrl×2</kbd>
              </span>
            )}
            <span>
              快捷键 <kbd className="keycap">{settings.shortcutToggle}</kbd>
            </span>
            <span>
              顺序出栈 <kbd className="keycap">{settings.shortcutStackPaste}</kbd>
            </span>
          </div>
        </footer>

        {/* Toast Notification Pill */}
        {toast && (
          <div className="fixed bottom-10 left-1/2 -translate-x-1/2 px-3.5 py-1.5 rounded-full bg-[#1b2029] text-[#f3f0e8] border border-[var(--accent)]/50 shadow-xl text-xs font-medium z-50">
            {toast}
          </div>
        )}
      </div>
    </div>
  );
};
