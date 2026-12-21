import React, { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  BookMarked,
  Check,
  CornerDownLeft,
  Pencil,
  Plus,
  Search,
  Trash2,
  Variable,
} from "lucide-react";
import type { SnippetItem } from "../types/clipon";
import { cliponApi, isTauriRuntime } from "../lib/api";
import { previewSnippetVariables } from "../lib/formatters";

interface SnippetsViewProps {
  onNotify: (msg: string) => void;
}

const PLACEHOLDERS = [
  { token: "{{date}}", desc: "当前日期" },
  { token: "{{time}}", desc: "当前时间" },
  { token: "{{datetime}}", desc: "完整日期时间" },
  { token: "{{clipboard}}", desc: "引用剪贴板当前文本" },
  { token: "{{uuid}}", desc: "随机 UUID" },
];

export const SnippetsView: React.FC<SnippetsViewProps> = ({ onNotify }) => {
  const [snippets, setSnippets] = useState<SnippetItem[]>([]);
  const [search, setSearch] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [editingSnippet, setEditingSnippet] = useState<SnippetItem | null>(null);
  const reqIdRef = useRef(0);
  const searchRef = useRef("");

  useEffect(() => {
    searchRef.current = search;
  }, [search]);

  const loadSnippets = useCallback(async (q?: string) => {
    const reqId = ++reqIdRef.current;
    const list = await cliponApi.getSnippets(q);
    if (reqId !== reqIdRef.current) return;
    setSnippets(list);
    setSelectedId((prev) => {
      if (list.length === 0) return null;
      if (prev && list.some((s) => s.id === prev)) return prev;
      return list[0].id;
    });
  }, []);

  useEffect(() => {
    loadSnippets(search);
  }, [search, loadSnippets]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    const p = listen("snippets-updated", () => {
      loadSnippets(searchRef.current);
    });
    return () => {
      p.then((fn) => fn());
    };
  }, [loadSnippets]);

  const activeSnippet = snippets.find((s) => s.id === selectedId) || null;

  const startNewSnippet = () => {
    setEditingSnippet({
      id: "",
      title: "",
      category: "常用回复",
      alias: "/",
      content: "",
      useCount: 0,
      createdAt: Date.now(),
      updatedAt: Date.now(),
    });
  };

  const handleSave = async () => {
    if (!editingSnippet) return;
    try {
      const saved = await cliponApi.saveSnippet(editingSnippet);
      setEditingSnippet(null);
      await loadSnippets(search);
      setSelectedId(saved.id);
      onNotify("常用片段已加密保存");
    } catch (err) {
      onNotify(String(err));
    }
  };

  const handleDelete = async (id: string) => {
    await cliponApi.deleteSnippet(id);
    await loadSnippets(search);
    onNotify("已删除片段");
  };

  const handlePasteSnippet = async (id: string) => {
    try {
      await cliponApi.pasteSnippet(id);
      await loadSnippets(search);
    } catch (err) {
      onNotify(String(err));
    }
  };

  return (
    <div className="flex-1 flex h-full overflow-hidden bg-[var(--bg-panel)]">
      {/* Left List */}
      <div className="w-[310px] shrink-0 border-r border-[var(--border-subtle)] flex flex-col bg-[var(--bg-shell)]/40">
        <div className="p-3 border-b border-[var(--border-subtle)] flex items-center gap-2">
          <div className="relative flex-1">
            <Search className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2" />
            <input
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索片段标题、/别名或正文…"
              className="w-full pl-8 pr-2.5 py-1.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none focus:border-[var(--accent)]"
            />
          </div>
          <button
            onClick={startNewSnippet}
            className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-xs font-semibold bg-[var(--accent)] text-white hover:opacity-90 shrink-0"
          >
            <Plus className="w-3.5 h-3.5" />
            新建
          </button>
        </div>

        <div className="flex-1 overflow-y-auto p-2 space-y-1">
          {snippets.length === 0 ? (
            <div className="p-6 text-center text-xs text-[var(--text-muted)]">
              暂无匹配片段，点击右上角「新建」创建模板
            </div>
          ) : (
            snippets.map((snip) => {
              const active = snip.id === selectedId && !editingSnippet;
              return (
                <button
                  key={snip.id}
                  onClick={() => {
                    setEditingSnippet(null);
                    setSelectedId(snip.id);
                  }}
                  onDoubleClick={() => handlePasteSnippet(snip.id)}
                  className={`w-full text-left px-3 py-2.5 rounded-lg border transition ${
                    active
                      ? "bg-[var(--accent-soft)] border-[var(--accent)]/40"
                      : "bg-transparent border-transparent hover:bg-[var(--bg-hover)]"
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs font-semibold text-[var(--text-primary)] truncate">
                      {snip.title}
                    </span>
                    {snip.alias && (
                      <code className="px-1.5 py-0.5 rounded text-[10.5px] font-mono bg-[var(--bg-elevated)] text-[var(--accent)]">
                        {snip.alias}
                      </code>
                    )}
                  </div>
                  <div className="flex items-center justify-between mt-1 text-[11px] text-[var(--text-muted)]">
                    <span>{snip.category}</span>
                    <span>使用 {snip.useCount} 次</span>
                  </div>
                </button>
              );
            })
          )}
        </div>
      </div>

      {/* Right Detail or Editor */}
      <div className="flex-1 flex flex-col min-w-0 h-full overflow-y-auto p-5">
        {editingSnippet ? (
          <div className="space-y-3.5 max-w-2xl">
            <h3 className="text-sm font-semibold text-[var(--text-primary)] flex items-center gap-2">
              <BookMarked className="w-4 h-4 text-[var(--accent)]" />
              <span>{editingSnippet.id ? "编辑常用片段" : "新建常用片段"}</span>
            </h3>

            <div className="grid grid-cols-3 gap-2.5">
              <div className="col-span-1">
                <label className="block text-[11px] text-[var(--text-secondary)] mb-1">
                  片段标题 *
                </label>
                <input
                  value={editingSnippet.title}
                  onChange={(e) =>
                    setEditingSnippet({ ...editingSnippet, title: e.target.value })
                  }
                  placeholder="如：日报抬头"
                  className="w-full px-2.5 py-1.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-strong)] text-xs text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                />
              </div>
              <div className="col-span-1">
                <label className="block text-[11px] text-[var(--text-secondary)] mb-1">
                  分组标签
                </label>
                <input
                  value={editingSnippet.category}
                  onChange={(e) =>
                    setEditingSnippet({ ...editingSnippet, category: e.target.value })
                  }
                  placeholder="办公效率 / 代码 / Prompt"
                  className="w-full px-2.5 py-1.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-strong)] text-xs text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                />
              </div>
              <div className="col-span-1">
                <label className="block text-[11px] text-[var(--text-secondary)] mb-1">
                  快捷触发词
                </label>
                <input
                  value={editingSnippet.alias}
                  onChange={(e) =>
                    setEditingSnippet({ ...editingSnippet, alias: e.target.value })
                  }
                  placeholder="/daily"
                  className="w-full px-2.5 py-1.5 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-strong)] text-xs font-mono text-[var(--text-primary)] focus:outline-none focus:border-[var(--accent)]"
                />
              </div>
            </div>

            <div>
              <div className="flex items-center justify-between mb-1">
                <label className="text-[11px] text-[var(--text-secondary)]">
                  片段模板内容（点击右侧标签插入动态变量）
                </label>
                <div className="flex items-center gap-1 flex-wrap">
                  {PLACEHOLDERS.map((p) => (
                    <button
                      key={p.token}
                      type="button"
                      onClick={() =>
                        setEditingSnippet({
                          ...editingSnippet,
                          content: editingSnippet.content + p.token,
                        })
                      }
                      className="px-1.5 py-0.5 rounded text-[10.5px] font-mono bg-[var(--bg-elevated)] hover:bg-[var(--bg-hover)] text-[var(--accent)] border border-[var(--border-subtle)]"
                      title={p.desc}
                    >
                      +{p.token}
                    </button>
                  ))}
                </div>
              </div>
              <textarea
                rows={7}
                value={editingSnippet.content}
                onChange={(e) =>
                  setEditingSnippet({ ...editingSnippet, content: e.target.value })
                }
                placeholder="输入常用文本、代码模板或 AI Prompt…"
                className="w-full p-3 rounded-lg bg-[var(--bg-elevated)] border border-[var(--border-strong)] text-xs font-mono text-[var(--text-primary)] leading-relaxed focus:outline-none focus:border-[var(--accent)] select-text"
              />
            </div>

            <div className="flex items-center justify-end gap-2 pt-1">
              <button
                onClick={() => setEditingSnippet(null)}
                className="px-3 py-1.5 rounded-lg text-xs bg-[var(--bg-elevated)] text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              >
                取消
              </button>
              <button
                onClick={handleSave}
                className="inline-flex items-center gap-1 px-3.5 py-1.5 rounded-lg text-xs font-semibold bg-[var(--accent)] text-white"
              >
                <Check className="w-3.5 h-3.5" />
                保存片段
              </button>
            </div>
          </div>
        ) : activeSnippet ? (
          <div className="space-y-4">
            <div className="flex items-center justify-between border-b border-[var(--border-subtle)] pb-3">
              <div>
                <div className="flex items-center gap-2">
                  <h3 className="text-sm font-semibold text-[var(--text-primary)]">
                    {activeSnippet.title}
                  </h3>
                  <span className="px-2 py-0.5 rounded text-[11px] bg-[var(--bg-elevated)] text-[var(--text-secondary)]">
                    {activeSnippet.category}
                  </span>
                  {activeSnippet.alias && (
                    <code className="px-2 py-0.5 rounded text-[11px] font-mono bg-[var(--accent-soft)] text-[var(--accent)]">
                      {activeSnippet.alias}
                    </code>
                  )}
                </div>
              </div>

              <div className="flex items-center gap-1.5">
                <button
                  onClick={() => handlePasteSnippet(activeSnippet.id)}
                  className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-semibold bg-[var(--accent)] text-white hover:opacity-90"
                >
                  <CornerDownLeft className="w-3.5 h-3.5" />
                  渲染变量并粘贴
                </button>
                <button
                  onClick={() => setEditingSnippet(activeSnippet)}
                  className="p-1.5 rounded-lg text-[var(--text-secondary)] hover:text-[var(--text-primary)] hover:bg-[var(--bg-hover)]"
                  title="编辑"
                >
                  <Pencil className="w-3.5 h-3.5" />
                </button>
                <button
                  onClick={() => handleDelete(activeSnippet.id)}
                  className="p-1.5 rounded-lg text-[var(--text-secondary)] hover:text-red-400 hover:bg-red-500/10"
                  title="删除"
                >
                  <Trash2 className="w-3.5 h-3.5" />
                </button>
              </div>
            </div>

            <div>
              <div className="text-[11px] font-medium text-[var(--text-muted)] mb-1.5">
                原始模板
              </div>
              <pre className="p-3.5 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] text-xs font-mono whitespace-pre-wrap text-[var(--text-primary)] leading-relaxed select-text m-0">
                {activeSnippet.content}
              </pre>
            </div>

            <div>
              <div className="text-[11px] font-medium text-[var(--text-muted)] mb-1.5 flex items-center gap-1">
                <Variable className="w-3.5 h-3.5 text-[var(--accent)]" />
                <span>动态变量实时渲染预览</span>
              </div>
              <pre className="p-3.5 rounded-xl bg-[var(--bg-shell)]/60 border border-[var(--border-subtle)] text-xs font-sans whitespace-pre-wrap text-[var(--text-secondary)] leading-relaxed select-text m-0">
                {previewSnippetVariables(activeSnippet.content)}
              </pre>
            </div>
          </div>
        ) : (
          <div className="flex-1 flex items-center justify-center text-xs text-[var(--text-muted)]">
            选择左侧常用片段或点击「新建」
          </div>
        )}
      </div>
    </div>
  );
};
