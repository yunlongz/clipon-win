import React, { useEffect, useState } from "react";
import {
  Check,
  Code2,
  Copy,
  CornerDownLeft,
  ExternalLink,
  FileText,
  Folder,
  File as FileIcon,
  Image as ImageIcon,
  Layers,
  Pencil,
  Pin,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import type { ClipItem } from "../types/clipon";
import { cliponApi } from "../lib/api";
import {
  computeContrastRatios,
  formatBytes,
  formatRelativeTime,
  tokenizeCodeLine,
  transformTextContent,
  type TextTransformAction,
} from "../lib/formatters";

interface ClipInspectorProps {
  clip: ClipItem | null;
  onPaste: (clip: ClipItem, plainTextOnly?: boolean, overrideText?: string) => void;
  onCopyOnly: (clip: ClipItem, plainTextOnly?: boolean, overrideText?: string) => void;
  onTogglePin: (clip: ClipItem) => void;
  onPushToStack: (clip: ClipItem) => void;
  onDelete: (clip: ClipItem) => void;
  onUpdateContent: (clip: ClipItem, newText: string) => Promise<void>;
  onNotify: (msg: string) => void;
}

const MAX_SYNTAX_HIGHLIGHT_LINES = 350;
const MAX_IMAGE_CACHE_ENTRIES = 16;
const fullImageCache = new Map<string, string>();

function getCachedFullImage(id: string): string | undefined {
  const hit = fullImageCache.get(id);
  if (hit !== undefined) {
    // Refresh LRU recency
    fullImageCache.delete(id);
    fullImageCache.set(id, hit);
  }
  return hit;
}

function setCachedFullImage(id: string, url: string) {
  if (fullImageCache.has(id)) {
    fullImageCache.delete(id);
  } else if (fullImageCache.size >= MAX_IMAGE_CACHE_ENTRIES) {
    const oldest = fullImageCache.keys().next().value;
    if (oldest !== undefined) fullImageCache.delete(oldest);
  }
  fullImageCache.set(id, url);
}

const ClipInspectorInner: React.FC<ClipInspectorProps> = ({
  clip,
  onPaste,
  onCopyOnly,
  onTogglePin,
  onPushToStack,
  onDelete,
  onUpdateContent,
  onNotify,
}) => {
  const [fullImageUrl, setFullImageUrl] = useState<string | null>(null);
  const [isEditing, setIsEditing] = useState(false);
  const [draftText, setDraftText] = useState("");
  const [copiedFeedback, setCopiedFeedback] = useState<string | null>(null);
  const [expandAllCode, setExpandAllCode] = useState(false);
  const copyTimerRef = React.useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
    };
  }, []);

  useEffect(() => {
    setIsEditing(false);
    setExpandAllCode(false);
    if (!clip) {
      setFullImageUrl(null);
      return;
    }
    setDraftText(clip.content);

    if (clip.kind === "image") {
      const cached = getCachedFullImage(clip.id);
      if (cached) {
        setFullImageUrl(cached);
        return;
      }
      setFullImageUrl(null);
      let cancelled = false;
      // Debounce rapid hover sweeps (35ms) so gliding over 10 images doesn't spam full PNG decrypts
      const timer = setTimeout(() => {
        cliponApi
          .getClipFullImage(clip.id)
          .then((dataUrl) => {
            setCachedFullImage(clip.id, dataUrl);
            if (!cancelled) setFullImageUrl(dataUrl);
          })
          .catch(() => {
            if (!cancelled && clip.thumbnailDataUrl) {
              setFullImageUrl(clip.thumbnailDataUrl);
            }
          });
      }, 35);
      return () => {
        cancelled = true;
        clearTimeout(timer);
      };
    } else {
      setFullImageUrl(null);
    }
  }, [clip?.id, clip?.content, clip?.kind, clip?.thumbnailDataUrl]);

  const codeLines = React.useMemo(() => {
    if (!clip || clip.kind !== "code") return [];
    return clip.content.split(/\r?\n/);
  }, [clip?.kind, clip?.content]);

  const tokenizedVisibleLines = React.useMemo(() => {
    if (codeLines.length === 0) return [];
    const slice = expandAllCode
      ? codeLines
      : codeLines.slice(0, MAX_SYNTAX_HIGHLIGHT_LINES);
    return slice.map((line) => tokenizeCodeLine(line));
  }, [codeLines, expandAllCode]);

  const lineCount = React.useMemo(() => {
    if (!clip || !clip.content) return 0;
    if (clip.kind === "code") return codeLines.length;
    let count = 1;
    for (let i = 0; i < clip.content.length; i++) {
      if (clip.content.charCodeAt(i) === 10) count++;
    }
    return count;
  }, [clip?.kind, clip?.content, codeLines.length]);

  const contrastRatios = React.useMemo(() => {
    if (!clip || clip.kind !== "color" || !clip.colorInfo) return null;
    return computeContrastRatios(clip.colorInfo.r, clip.colorInfo.g, clip.colorInfo.b);
  }, [clip?.kind, clip?.colorInfo]);

  if (!clip) {
    return (
      <div className="flex-1 flex flex-col items-center justify-center p-8 text-center text-[var(--text-muted)]">
        <FileText className="w-10 h-10 mb-3 opacity-30" />
        <p className="text-sm font-medium text-[var(--text-secondary)]">未选择剪贴板条目</p>
        <p className="text-xs mt-1">在任何软件中按 Ctrl+C 复制内容，这里会自动加密归档</p>
      </div>
    );
  }

  const handleQuickTransform = async (action: TextTransformAction) => {
    try {
      const next = transformTextContent(clip.content, action);
      await onUpdateContent(clip, next);
      onNotify("已完成文本格式转换并加密保存");
    } catch {
      onNotify("转换失败：当前文本不是合法的 JSON 格式");
    }
  };

  const handleSaveEdit = async () => {
    if (!draftText.trim()) return;
    await onUpdateContent(clip, draftText);
    setIsEditing(false);
    onNotify("条目内容已更新");
  };

  const triggerCopyBadge = (label: string, textToCopy: string) => {
    onCopyOnly(clip, true, textToCopy);
    setCopiedFeedback(label);
    if (copyTimerRef.current) clearTimeout(copyTimerRef.current);
    copyTimerRef.current = setTimeout(() => setCopiedFeedback(null), 1400);
  };

  return (
    <div className="flex-1 flex flex-col min-w-0 h-full bg-[var(--bg-panel)]">
      {/* Top Action Toolbar */}
      <div className="flex items-center justify-between px-4 py-2.5 border-b border-[var(--border-subtle)] gap-2">
        <div className="flex items-center gap-1.5 flex-wrap">
          <button
            onClick={() => onPaste(clip, false)}
            className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md text-xs font-semibold text-white bg-[var(--accent)] hover:opacity-90 transition shadow-sm"
            title="切回原窗口并粘贴 (Enter)"
          >
            <CornerDownLeft className="w-3.5 h-3.5" />
            <span>粘贴</span>
            <kbd className="ml-0.5 px-1 py-0.2 text-[10px] bg-black/20 rounded font-mono">↵</kbd>
          </button>

          {clip.kind !== "image" && (
            <button
              onClick={() => onPaste(clip, true)}
              className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-md text-xs font-medium bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)] border border-[var(--border-subtle)] transition"
              title="剥离富文本样式纯文本粘贴 (Shift+Enter)"
            >
              <span>纯文本</span>
              <kbd className="text-[10px] opacity-75 font-mono">⇧↵</kbd>
            </button>
          )}

          <button
            onClick={() => onCopyOnly(clip, false)}
            className="inline-flex items-center gap-1 px-2 py-1.5 rounded-md text-xs text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition"
            title="仅写入系统剪贴板（不隐藏面板）"
          >
            <Copy className="w-3.5 h-3.5" />
            <span>仅复制</span>
          </button>
        </div>

        <div className="flex items-center gap-1">
          <button
            onClick={() => onPushToStack(clip)}
            className="inline-flex items-center gap-1 px-2 py-1.5 rounded-md text-xs text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)] transition"
            title="加入粘贴栈队列 (Ctrl+S)"
          >
            <Layers className="w-3.5 h-3.5" />
            <span>入栈</span>
          </button>

          <button
            onClick={() => onTogglePin(clip)}
            className={`inline-flex items-center gap-1 px-2 py-1.5 rounded-md text-xs transition ${
              clip.isPinned
                ? "text-[var(--accent)] bg-[var(--accent-soft)] font-semibold"
                : "text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
            }`}
            title="固定/取消固定 (Ctrl+P)"
          >
            <Pin className="w-3.5 h-3.5" />
            <span>{clip.isPinned ? "已固定" : "固定"}</span>
          </button>

          {clip.kind !== "image" && clip.kind !== "files" && (
            <button
              onClick={() => setIsEditing((v) => !v)}
              className={`p-1.5 rounded-md text-xs transition ${
                isEditing
                  ? "text-[var(--accent)] bg-[var(--accent-soft)]"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
              }`}
              title="编辑文本内容"
            >
              <Pencil className="w-3.5 h-3.5" />
            </button>
          )}

          <button
            onClick={() => onDelete(clip)}
            className="p-1.5 rounded-md text-xs text-[var(--text-secondary)] hover:text-red-400 hover:bg-red-500/10 transition"
            title="删除条目 (Delete)"
          >
            <Trash2 className="w-3.5 h-3.5" />
          </button>
        </div>
      </div>

      {/* Main Content Body */}
      <div className="flex-1 overflow-y-auto p-4">
        {isEditing ? (
          <div className="flex flex-col h-full gap-2.5">
            <textarea
              value={draftText}
              onChange={(e) => setDraftText(e.target.value)}
              className="flex-1 w-full p-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-strong)] text-[var(--text-primary)] font-mono text-xs leading-relaxed focus:outline-none focus:border-[var(--accent)] resize-none select-text"
              autoFocus
            />
            <div className="flex items-center justify-end gap-2">
              <button
                onClick={() => {
                  setIsEditing(false);
                  setDraftText(clip.content);
                }}
                className="inline-flex items-center gap-1 px-3 py-1.5 rounded-md text-xs bg-[var(--bg-elevated)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              >
                <X className="w-3.5 h-3.5" />
                取消
              </button>
              <button
                onClick={handleSaveEdit}
                className="inline-flex items-center gap-1 px-3 py-1.5 rounded-md text-xs font-semibold bg-[var(--accent)] text-white"
              >
                <Check className="w-3.5 h-3.5" />
                加密保存
              </button>
            </div>
          </div>
        ) : (
          <>
            {/* 1. COLOR INSPECTOR */}
            {clip.kind === "color" && clip.colorInfo && (
              <div className="space-y-4">
                <div
                  className="w-full h-32 rounded-xl border border-[var(--border-strong)] shadow-inner flex items-end p-3.5"
                  style={{ backgroundColor: clip.colorInfo.hex }}
                >
                  <span className="px-2.5 py-1 rounded-md text-xs font-mono font-semibold bg-black/65 text-white backdrop-blur-sm">
                    {clip.colorInfo.hex}
                  </span>
                </div>

                <div className="grid grid-cols-1 gap-2">
                  {(
                    [
                      ["HEX", clip.colorInfo.hex],
                      ["RGB", clip.colorInfo.rgb],
                      ["HSL", clip.colorInfo.hsl],
                    ] as const
                  ).map(([label, val]) => (
                    <div
                      key={label}
                      className="flex items-center justify-between px-3 py-2 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)]"
                    >
                      <div className="flex items-center gap-3">
                        <span className="text-[11px] font-semibold text-[var(--text-muted)] w-8">
                          {label}
                        </span>
                        <code className="text-xs font-mono text-[var(--text-primary)] select-text">
                          {val}
                        </code>
                      </div>
                      <div className="flex items-center gap-1.5">
                        <button
                          onClick={() => triggerCopyBadge(label, val)}
                          className="px-2 py-1 rounded text-[11px] bg-[var(--bg-panel)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] border border-[var(--border-subtle)]"
                        >
                          {copiedFeedback === label ? "已复制" : "复制"}
                        </button>
                        <button
                          onClick={() => onPaste(clip, true, val)}
                          className="px-2 py-1 rounded text-[11px] font-medium bg-[var(--accent-soft)] text-[var(--accent)] hover:opacity-90"
                        >
                          直接粘贴
                        </button>
                      </div>
                    </div>
                  ))}
                </div>

                {contrastRatios && (
                  <div className="grid grid-cols-2 gap-2 text-xs">
                    <div className="p-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
                      <span className="text-[var(--text-muted)] block text-[11px]">
                        深色背景对比度 (#111317)
                      </span>
                      <span className="font-mono font-semibold text-[var(--text-primary)]">
                        {contrastRatios.onDark}
                      </span>
                    </div>
                    <div className="p-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
                      <span className="text-[var(--text-muted)] block text-[11px]">
                        纯白背景对比度 (#FFFFFF)
                      </span>
                      <span className="font-mono font-semibold text-[var(--text-primary)]">
                        {contrastRatios.onWhite}
                      </span>
                    </div>
                  </div>
                )}
              </div>
            )}

            {/* 2. IMAGE INSPECTOR */}
            {clip.kind === "image" && (
              <div className="space-y-3">
                <div className="checkerboard-bg rounded-xl border border-[var(--border-subtle)] p-3 flex items-center justify-center min-h-[240px] max-h-[360px] overflow-hidden">
                  {fullImageUrl || clip.thumbnailDataUrl ? (
                    <img
                      src={fullImageUrl || clip.thumbnailDataUrl || ""}
                      alt={clip.preview}
                      className="max-w-full max-h-[330px] object-contain rounded shadow-sm"
                    />
                  ) : (
                    <div className="flex flex-col items-center text-[var(--text-muted)] text-xs">
                      <ImageIcon className="w-8 h-8 mb-1 opacity-40" />
                      <span>正在解密原图数据…</span>
                    </div>
                  )}
                </div>
                <div className="flex items-center gap-4 text-xs text-[var(--text-secondary)] px-1">
                  <span>
                    分辨率:{" "}
                    <strong className="font-mono text-[var(--text-primary)]">
                      {clip.imageWidth} × {clip.imageHeight} px
                    </strong>
                  </span>
                  {clip.imageSizeBytes != null && (
                    <span>
                      加密前 PNG 体积:{" "}
                      <strong className="font-mono text-[var(--text-primary)]">
                        {formatBytes(clip.imageSizeBytes)}
                      </strong>
                    </span>
                  )}
                </div>
              </div>
            )}

            {/* 3. FILES INSPECTOR */}
            {clip.kind === "files" && clip.files && (
              <div className="space-y-2">
                <div className="text-xs text-[var(--text-secondary)] mb-2">
                  共 {clip.files.length} 个文件/文件夹（按 <kbd className="keycap">Enter</kbd>{" "}
                  粘贴文件本身，按 <kbd className="keycap">Shift+Enter</kbd> 粘贴路径文本）
                </div>
                {clip.files.map((f, idx) => (
                  <div
                    key={`${f.path}-${idx}`}
                    className="flex items-center justify-between p-2.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] gap-3"
                  >
                    <div className="flex items-center gap-2.5 min-w-0">
                      {f.isDir ? (
                        <Folder className="w-4 h-4 text-[var(--accent)] shrink-0" />
                      ) : (
                        <FileIcon className="w-4 h-4 text-[var(--text-secondary)] shrink-0" />
                      )}
                      <div className="min-w-0">
                        <div className="text-xs font-medium text-[var(--text-primary)] truncate">
                          {f.name}
                        </div>
                        <div className="text-[11px] font-mono text-[var(--text-muted)] truncate select-text">
                          {f.path}
                        </div>
                      </div>
                    </div>
                    <div className="flex items-center gap-2 shrink-0 text-[11px]">
                      {!f.isDir && (
                        <span className="font-mono text-[var(--text-secondary)]">
                          {formatBytes(f.sizeBytes)}
                        </span>
                      )}
                      <span
                        className={`px-1.5 py-0.5 rounded text-[10px] ${
                          f.exists
                            ? "bg-emerald-500/15 text-emerald-400"
                            : "bg-red-500/15 text-red-400"
                        }`}
                      >
                        {f.exists ? (f.isDir ? "文件夹" : "存在") : "已移除"}
                      </span>
                    </div>
                  </div>
                ))}
              </div>
            )}

            {/* 4. LINK INSPECTOR */}
            {clip.kind === "link" && (
              <div className="space-y-3">
                <div className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-2">
                  <div className="flex items-center justify-between">
                    <span className="text-xs font-semibold text-[var(--accent)]">
                      {clip.urlDomain || "Web Link"}
                    </span>
                    <button
                      onClick={() => cliponApi.openUrlInBrowser(clip.content)}
                      className="inline-flex items-center gap-1 px-2.5 py-1 rounded-md text-xs font-medium bg-[var(--bg-panel)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)] border border-[var(--border-subtle)] transition"
                    >
                      <ExternalLink className="w-3.5 h-3.5" />
                      在浏览器中打开
                    </button>
                  </div>
                  <p className="text-xs font-mono text-[var(--text-primary)] break-all select-text leading-relaxed">
                    {clip.content}
                  </p>
                </div>
              </div>
            )}

            {/* 5. CODE INSPECTOR WITH SYNTAX HIGHLIGHTING */}
            {clip.kind === "code" && (
              <div className="space-y-2.5">
                <div className="flex items-center justify-between">
                  <div className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded text-[11px] font-mono uppercase bg-[var(--bg-elevated)] text-[var(--accent)] border border-[var(--border-subtle)]">
                    <Code2 className="w-3.5 h-3.5" />
                    <span>{clip.codeLanguage || "code"}</span>
                  </div>
                  <div className="flex items-center gap-1.5">
                    {clip.codeLanguage === "json" && (
                      <>
                        <button
                          onClick={() => handleQuickTransform("pretty_json")}
                          className="px-2 py-0.5 rounded text-[11px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] border border-[var(--border-subtle)]"
                        >
                          美化 JSON
                        </button>
                        <button
                          onClick={() => handleQuickTransform("minify_json")}
                          className="px-2 py-0.5 rounded text-[11px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] border border-[var(--border-subtle)]"
                        >
                          压缩 JSON
                        </button>
                      </>
                    )}
                    <button
                      onClick={() => handleQuickTransform("trim_lines")}
                      className="px-2 py-0.5 rounded text-[11px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] border border-[var(--border-subtle)]"
                    >
                      清理空行
                    </button>
                  </div>
                </div>

                <div className="rounded-xl bg-[#0e1116] border border-[var(--border-subtle)] p-3 overflow-x-auto select-text">
                  <pre className="text-xs font-mono leading-5 m-0">
                    {tokenizedVisibleLines.map((tokens, lineIdx) => (
                      <div key={lineIdx} className="table-row">
                        <span className="table-cell pr-3 text-right select-none text-[#4e5666] text-[11px]">
                          {lineIdx + 1}
                        </span>
                        <span className="table-cell whitespace-pre-wrap break-all text-[#e6e1d8]">
                          {tokens.length === 0 ? "\u00A0" : null}
                          {tokens.map((tok, tIdx) => {
                            const cls =
                              tok.type === "keyword"
                                ? "text-[#e07036] font-semibold"
                                : tok.type === "string"
                                  ? "text-[#8ab87a]"
                                  : tok.type === "number"
                                    ? "text-[#d9a45b]"
                                    : tok.type === "property"
                                      ? "text-[#79a8d8]"
                                      : tok.type === "comment"
                                        ? "text-[#687080] italic"
                                        : "";
                            return (
                              <span key={tIdx} className={cls}>
                                {tok.value}
                              </span>
                            );
                          })}
                        </span>
                      </div>
                    ))}
                  </pre>
                  {!expandAllCode && codeLines.length > MAX_SYNTAX_HIGHLIGHT_LINES && (
                    <div className="mt-2 pt-2 border-t border-white/10 flex items-center justify-between text-[11px] text-[#9aa2b1]">
                      <span>
                        已快速渲染前 {MAX_SYNTAX_HIGHLIGHT_LINES} 行（共 {codeLines.length} 行，粘贴时完整保留全部内容）
                      </span>
                      <button
                        onClick={() => setExpandAllCode(true)}
                        className="px-2 py-0.5 rounded bg-[var(--accent-soft)] text-[var(--accent)] hover:opacity-90 font-medium"
                      >
                        展开全部 {codeLines.length} 行
                      </button>
                    </div>
                  )}
                </div>
              </div>
            )}

            {/* 6. PLAIN / RICH TEXT INSPECTOR */}
            {clip.kind === "text" && (
              <div className="space-y-2.5">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-1.5">
                    {clip.htmlContent && (
                      <span className="px-2 py-0.5 rounded text-[10.5px] bg-[var(--accent-soft)] text-[var(--accent)] font-medium">
                        含富文本 HTML 样式
                      </span>
                    )}
                  </div>
                  <div className="flex items-center gap-1">
                    <button
                      onClick={() => handleQuickTransform("trim_lines")}
                      className="inline-flex items-center gap-1 px-2 py-0.5 rounded text-[11px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] border border-[var(--border-subtle)]"
                    >
                      <Sparkles className="w-3 h-3" />
                      去空行与首尾空格
                    </button>
                    <button
                      onClick={() => handleQuickTransform("upper")}
                      className="px-2 py-0.5 rounded text-[11px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] border border-[var(--border-subtle)]"
                    >
                      大写
                    </button>
                    <button
                      onClick={() => handleQuickTransform("lower")}
                      className="px-2 py-0.5 rounded text-[11px] bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-secondary)] border border-[var(--border-subtle)]"
                    >
                      小写
                    </button>
                  </div>
                </div>

                <div className="rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] p-3.5 select-text">
                  <pre className="text-[12.5px] font-sans whitespace-pre-wrap break-words text-[var(--text-primary)] leading-relaxed m-0">
                    {clip.content}
                  </pre>
                </div>
              </div>
            )}
          </>
        )}
      </div>

      {/* Bottom Metadata Strip */}
      <div className="px-4 py-2 border-t border-[var(--border-subtle)] bg-[var(--bg-shell)]/50 flex items-center justify-between text-[11px] text-[var(--text-muted)]">
        <div className="flex items-center gap-3 truncate">
          <span>
            来源: <strong className="text-[var(--text-secondary)]">{clip.sourceApp}</strong>
          </span>
          {clip.kind !== "image" && clip.kind !== "files" && (
            <span>
              {clip.charCount} 字符 · {lineCount} 行
            </span>
          )}
          {clip.copyCount > 1 && <span>重复复制 ×{clip.copyCount}</span>}
        </div>
        <div className="shrink-0">{formatRelativeTime(clip.updatedAt)}</div>
      </div>
    </div>
  );
};

export const ClipInspector = React.memo(ClipInspectorInner);
