import React, { useState } from "react";
import {
  ArrowDownUp,
  CornerDownLeft,
  Layers,
  ListOrdered,
  Radio,
  Trash2,
  X,
} from "lucide-react";
import type { StackOrder, StackState } from "../types/clipon";

interface PasteStackViewProps {
  stack: StackState;
  shortcutLabel: string;
  onToggleCollect: (enabled: boolean) => void;
  onChangeOrder: (order: StackOrder) => void;
  onPopAndPaste: () => void;
  onMergeAndPaste: (separatorMode: string, clearAfter: boolean) => void;
  onRemoveEntry: (entryId: string) => void;
  onClearStack: () => void;
}

export const PasteStackView: React.FC<PasteStackViewProps> = ({
  stack,
  shortcutLabel,
  onToggleCollect,
  onChangeOrder,
  onPopAndPaste,
  onMergeAndPaste,
  onRemoveEntry,
  onClearStack,
}) => {
  const [separatorMode, setSeparatorMode] = useState("newline");
  const [clearAfterMerge, setClearAfterMerge] = useState(true);

  const orderedItems =
    stack.order === "fifo" ? stack.items : [...stack.items].reverse();

  return (
    <div className="flex-1 flex flex-col h-full overflow-hidden bg-[var(--bg-panel)]">
      {/* Top Control Header */}
      <div className="px-5 py-3.5 border-b border-[var(--border-subtle)] flex items-center justify-between gap-4 flex-wrap">
        <div className="flex items-center gap-3">
          <button
            onClick={() => onToggleCollect(!stack.collectMode)}
            className={`inline-flex items-center gap-2 px-3.5 py-1.5 rounded-lg text-xs font-semibold border transition ${
              stack.collectMode
                ? "bg-[var(--accent)] text-white border-transparent shadow-sm"
                : "bg-[var(--bg-elevated)] text-[var(--text-primary)] border-[var(--border-strong)] hover:bg-[var(--bg-hover)]"
            }`}
          >
            <Radio className={`w-3.5 h-3.5 ${stack.collectMode ? "animate-pulse" : ""}`} />
            <span>{stack.collectMode ? "自动收集模式：开启中" : "开启自动收集模式"}</span>
          </button>

          <div className="inline-flex rounded-lg p-0.5 bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs">
            <button
              onClick={() => onChangeOrder("fifo")}
              className={`px-2.5 py-1 rounded-md transition ${
                stack.order === "fifo"
                  ? "bg-[var(--bg-panel)] text-[var(--text-primary)] font-semibold shadow-sm"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
              title="先复制的先粘贴 (1 → 2 → 3)"
            >
              FIFO 先进先出
            </button>
            <button
              onClick={() => onChangeOrder("lifo")}
              className={`px-2.5 py-1 rounded-md transition ${
                stack.order === "lifo"
                  ? "bg-[var(--bg-panel)] text-[var(--text-primary)] font-semibold shadow-sm"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              }`}
              title="后复制的先粘贴 (3 → 2 → 1)"
            >
              LIFO 后进先出
            </button>
          </div>
        </div>

        <div className="flex items-center gap-2">
          {stack.items.length > 0 && (
            <>
              <button
                onClick={onPopAndPaste}
                className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-semibold bg-[var(--accent)] text-white hover:opacity-90 transition"
              >
                <CornerDownLeft className="w-3.5 h-3.5" />
                <span>粘贴下一条</span>
                <kbd className="px-1 text-[10px] bg-black/20 rounded font-mono">
                  {shortcutLabel}
                </kbd>
              </button>

              <button
                onClick={onClearStack}
                className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-xs text-[var(--text-secondary)] hover:text-red-400 hover:bg-red-500/10 transition"
              >
                <Trash2 className="w-3.5 h-3.5" />
                清空队列
              </button>
            </>
          )}
        </div>
      </div>

      {/* Main Queue Area */}
      <div className="flex-1 overflow-y-auto p-5">
        {orderedItems.length === 0 ? (
          <div className="h-full flex flex-col items-center justify-center text-center max-w-md mx-auto">
            <div className="w-12 h-12 rounded-2xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] flex items-center justify-center mb-3">
              <Layers className="w-6 h-6 text-[var(--accent)]" />
            </div>
            <h3 className="text-sm font-semibold text-[var(--text-primary)]">
              Paste Stack 顺序粘贴栈为空
            </h3>
            <p className="text-xs text-[var(--text-secondary)] mt-1.5 leading-relaxed">
              开启左上角<strong>「自动收集模式」</strong>后，你在任意窗口连续按{" "}
              <kbd className="keycap">Ctrl+C</kbd> 复制的多段资料会依次入栈；随后在目标表格或文档中连按{" "}
              <kbd className="keycap">{shortcutLabel}</kbd> 即可逐条顺序粘贴，或一键合并成列表粘贴。
            </p>
          </div>
        ) : (
          <div className="space-y-2 max-w-3xl mx-auto">
            <div className="flex items-center justify-between text-xs text-[var(--text-muted)] pb-1">
              <span className="inline-flex items-center gap-1.5">
                <ArrowDownUp className="w-3.5 h-3.5" />
                当前按 {stack.order === "fifo" ? "先进先出 (FIFO)" : "后进先出 (LIFO)"}{" "}
                顺序排列，共 {orderedItems.length} 项
              </span>
              <span>按 {shortcutLabel} 每次弹出第 #1 项并自动粘贴</span>
            </div>

            {orderedItems.map((item, idx) => (
              <div
                key={item.entryId}
                className={`flex items-center justify-between gap-3 px-3.5 py-2.5 rounded-xl border transition ${
                  idx === 0
                    ? "bg-[var(--accent-soft)] border-[var(--accent)]/40"
                    : "bg-[var(--bg-elevated)] border-[var(--border-subtle)]"
                }`}
              >
                <div className="flex items-center gap-3 min-w-0">
                  <span
                    className={`px-2 py-0.5 rounded-md text-[11px] font-mono font-semibold shrink-0 ${
                      idx === 0
                        ? "bg-[var(--accent)] text-white"
                        : "bg-[var(--bg-panel)] text-[var(--text-secondary)]"
                    }`}
                  >
                    {idx === 0 ? "#1 下一条" : `#${idx + 1}`}
                  </span>
                  <span className="text-xs text-[var(--text-primary)] truncate font-mono">
                    {item.preview}
                  </span>
                </div>
                <button
                  onClick={() => onRemoveEntry(item.entryId)}
                  className="p-1 rounded hover:bg-black/15 text-[var(--text-muted)] hover:text-[var(--text-primary)] shrink-0"
                  title="移出队列"
                >
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            ))}
          </div>
        )}
      </div>

      {/* Bottom Merge & Paste All Bar */}
      {orderedItems.length > 0 && (
        <div className="px-5 py-3 border-t border-[var(--border-subtle)] bg-[var(--bg-shell)]/60 flex items-center justify-between gap-3 flex-wrap">
          <div className="flex items-center gap-2.5 text-xs">
            <ListOrdered className="w-4 h-4 text-[var(--accent)]" />
            <span className="text-[var(--text-secondary)]">合并分隔格式：</span>
            <select
              value={separatorMode}
              onChange={(e) => setSeparatorMode(e.target.value)}
              className="px-2.5 py-1 rounded-md bg-[var(--bg-elevated)] border border-[var(--border-strong)] text-[var(--text-primary)] text-xs focus:outline-none"
            >
              <option value="newline">多行文本（换行符分隔）</option>
              <option value="bullet">Markdown 无序列表 (- item)</option>
              <option value="numbered">编号清单 (1. item)</option>
              <option value="comma">逗号拼接 (a, b, c)</option>
              <option value="space">空格拼接 (a b c)</option>
            </select>

            <label className="inline-flex items-center gap-1.5 ml-2 text-[var(--text-secondary)] cursor-pointer">
              <input
                type="checkbox"
                checked={clearAfterMerge}
                onChange={(e) => setClearAfterMerge(e.target.checked)}
                className="accent-[var(--accent)]"
              />
              <span>合并粘贴后清空栈</span>
            </label>
          </div>

          <button
            onClick={() => onMergeAndPaste(separatorMode, clearAfterMerge)}
            className="inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-lg text-xs font-semibold bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--text-primary)] border border-[var(--border-strong)] transition"
          >
            <span>一键合并全部并粘贴 ({orderedItems.length} 项)</span>
          </button>
        </div>
      )}
    </div>
  );
};
