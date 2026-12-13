import React, { useEffect, useState } from "react";
import {
  Cloud,
  KeyRound,
  Lock,
  Plus,
  RefreshCw,
  ShieldCheck,
  Sliders,
  Trash2,
} from "lucide-react";
import {
  disable as disableAutostart,
  enable as enableAutostart,
  isEnabled as isAutostartEnabled,
} from "@tauri-apps/plugin-autostart";
import type {
  AppSettings,
  ExclusionRule,
  RuleKind,
  SyncResult,
  VaultStats,
} from "../types/clipon";
import { cliponApi, isTauriRuntime } from "../lib/api";
import { formatRelativeTime } from "../lib/formatters";

interface SettingsRulesViewProps {
  settings: AppSettings;
  onSettingsChange: (next: AppSettings) => Promise<void>;
  onClearUnpinned: () => Promise<void>;
  onNotify: (msg: string) => void;
}

export const SettingsRulesView: React.FC<SettingsRulesViewProps> = ({
  settings,
  onSettingsChange,
  onClearUnpinned,
  onNotify,
}) => {
  const [rules, setRules] = useState<ExclusionRule[]>([]);
  const [stats, setStats] = useState<VaultStats | null>(null);
  const [autostart, setAutostart] = useState(false);

  const [newRuleName, setNewRuleName] = useState("");
  const [newRuleKind, setNewRuleKind] = useState<RuleKind>("app_process");
  const [newRulePattern, setNewRulePattern] = useState("");

  const [syncFolder, setSyncFolder] = useState(settings.syncFolderPath || "");
  const [syncPassphrase, setSyncPassphrase] = useState("");
  const [syncing, setSyncing] = useState(false);
  const [lastSyncResult, setLastSyncResult] = useState<SyncResult | null>(null);

  const [draftToggleKey, setDraftToggleKey] = useState(settings.shortcutToggle);
  const [draftStackKey, setDraftStackKey] = useState(settings.shortcutStackPaste);

  const refreshData = async () => {
    const [rList, vStats] = await Promise.all([
      cliponApi.getExclusionRules(),
      cliponApi.getVaultStatistics(),
    ]);
    setRules(rList);
    setStats(vStats);
    if (isTauriRuntime()) {
      isAutostartEnabled()
        .then(setAutostart)
        .catch(() => {});
    }
  };

  useEffect(() => {
    refreshData();
  }, []);

  useEffect(() => {
    setSyncFolder(settings.syncFolderPath || "");
    setDraftToggleKey(settings.shortcutToggle);
    setDraftStackKey(settings.shortcutStackPaste);
  }, [settings]);

  const handleToggleAutostart = async (next: boolean) => {
    try {
      if (next) {
        await enableAutostart();
      } else {
        await disableAutostart();
      }
      setAutostart(next);
      onNotify(next ? "已开启开机自动后台启动" : "已关闭开机自启");
    } catch (err) {
      onNotify(`开机自启设置失败: ${err}`);
    }
  };

  const handleToggleRule = async (rule: ExclusionRule) => {
    const saved = await cliponApi.saveExclusionRule({
      ...rule,
      enabled: !rule.enabled,
    });
    setRules((prev) => prev.map((r) => (r.id === saved.id ? saved : r)));
  };

  const handleAddRule = async () => {
    if (!newRuleName.trim() || !newRulePattern.trim()) {
      onNotify("请填写规则名称与匹配进程名/正则表达式");
      return;
    }
    try {
      await cliponApi.saveExclusionRule({
        id: "",
        name: newRuleName.trim(),
        ruleKind: newRuleKind,
        pattern: newRulePattern.trim(),
        enabled: true,
        isBuiltin: false,
      });
      setNewRuleName("");
      setNewRulePattern("");
      await refreshData();
      onNotify("隐私排除规则已添加");
    } catch (err) {
      onNotify(String(err));
    }
  };

  const handleDeleteRule = async (id: string) => {
    await cliponApi.deleteExclusionRule(id);
    await refreshData();
    onNotify("已移除规则");
  };

  const handleRunSync = async () => {
    if (!syncFolder.trim()) {
      onNotify("请填写本地或网盘挂载同步目录（例如 D:\\OneDrive\\CliponSync）");
      return;
    }
    if (syncPassphrase.trim().length < 4) {
      onNotify("请输入至少 4 位端到端加密同步密码");
      return;
    }
    setSyncing(true);
    try {
      const res = await cliponApi.runE2eeSync(syncFolder.trim(), syncPassphrase);
      setLastSyncResult(res);
      await onSettingsChange({
        ...settings,
        syncFolderPath: syncFolder.trim(),
        lastSyncedAt: res.syncedAt,
      });
      await refreshData();
      onNotify(
        `端到端加密同步成功：共 ${res.syncedPinnedCount} 条固定项、${res.syncedSnippetsCount} 条片段`
      );
    } catch (err) {
      onNotify(String(err));
    } finally {
      setSyncing(false);
    }
  };

  const handleSaveShortcuts = async () => {
    await onSettingsChange({
      ...settings,
      shortcutToggle: draftToggleKey.trim() || "Alt+Shift+V",
      shortcutStackPaste: draftStackKey.trim() || "Alt+Shift+B",
    });
    onNotify("全局快捷键已更新并立即生效");
  };

  return (
    <div className="flex-1 overflow-y-auto p-5 bg-[var(--bg-panel)]">
      <div className="max-w-3xl mx-auto space-y-5">
        {/* 1. Local Encryption Vault Banner */}
        <section className="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)]">
          <div className="flex items-start justify-between gap-4">
            <div className="flex items-start gap-3">
              <div className="p-2 rounded-lg bg-emerald-500/15 text-emerald-400 mt-0.5">
                <Lock className="w-4 h-4" />
              </div>
              <div>
                <h3 className="text-xs font-semibold text-[var(--text-primary)]">
                  本地零遥测静态加密保险库（Local-First Encrypted Vault）
                </h3>
                <p className="text-[11.5px] text-[var(--text-secondary)] mt-0.5">
                  密钥保护：<strong className="font-mono">{stats?.keyProtection || "Windows DPAPI + AES-256-GCM"}</strong> ·
                  无账号绑定、无云端上报，SQLite 与截图缓存落盘均为密文。
                </p>
              </div>
            </div>
            {stats && (
              <div className="text-right text-[11px] font-mono text-[var(--text-secondary)] shrink-0">
                <div>加密历史: {stats.totalClips} 条</div>
                <div>固定保留: {stats.pinnedClips} 条 · 片段: {stats.snippetsCount} 条</div>
              </div>
            )}
          </div>
        </section>

        {/* 2. Shortcuts & Core Preferences */}
        <section className="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3.5">
          <h3 className="text-xs font-semibold text-[var(--text-primary)] flex items-center gap-2">
            <Sliders className="w-3.5 h-3.5 text-[var(--accent)]" />
            <span>全局快捷键与常规行为</span>
          </h3>

          <div className="grid grid-cols-2 gap-3">
            <div>
              <label className="block text-[11px] text-[var(--text-secondary)] mb-1">
                呼出 / 隐藏搜索浮窗热键
              </label>
              <input
                value={draftToggleKey}
                onChange={(e) => setDraftToggleKey(e.target.value)}
                placeholder="Alt+Shift+V"
                className="w-full px-2.5 py-1.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs font-mono text-[var(--text-primary)]"
              />
            </div>
            <div>
              <label className="block text-[11px] text-[var(--text-secondary)] mb-1">
                Paste Stack 弹出并粘贴下一条热键
              </label>
              <div className="flex gap-2">
                <input
                  value={draftStackKey}
                  onChange={(e) => setDraftStackKey(e.target.value)}
                  placeholder="Alt+Shift+B"
                  className="flex-1 px-2.5 py-1.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs font-mono text-[var(--text-primary)]"
                />
                <button
                  onClick={handleSaveShortcuts}
                  className="px-3 py-1.5 rounded-lg text-xs font-semibold bg-[var(--accent)] text-white shrink-0"
                >
                  应用热键
                </button>
              </div>
            </div>
          </div>

          {/* Gesture Invocation (Hold Ctrl+V / Double Ctrl) */}
          <div className="p-3 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-subtle)] space-y-2.5">
            <div className="flex items-center justify-between gap-3">
              <div>
                <div className="text-xs font-medium text-[var(--text-primary)]">
                  长按 <kbd className="keycap">Ctrl+V</kbd> 呼出剪贴板历史（推荐）
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                  短按正常粘贴；长按弹出历史面板（按住 Ctrl 点 <kbd className="keycap">V</kbd> 可快速切换），松开 Ctrl 后窗口保持打开，<strong>鼠标单击条目或按 Enter</strong> 立即粘贴并关闭。
                </div>
              </div>
              <div className="flex items-center gap-2 shrink-0">
                {settings.holdCtrlVEnabled && (
                  <select
                    value={settings.holdCtrlVMs}
                    onChange={async (e) => {
                      const ms = Number(e.target.value);
                      await onSettingsChange({ ...settings, holdCtrlVMs: ms });
                      onNotify(`长按 Ctrl+V 触发阈值已调整为 ${ms}ms`);
                    }}
                    className="px-2 py-1 rounded-md bg-[var(--bg-elevated)] border border-[var(--border-strong)] text-[11px] font-mono text-[var(--text-primary)]"
                  >
                    <option value={160}>160ms（闪电）</option>
                    <option value={200}>200ms（极速）</option>
                    <option value={240}>240ms（推荐）</option>
                    <option value={300}>300ms（标准）</option>
                    <option value={400}>400ms（稳健）</option>
                  </select>
                )}
                <input
                  type="checkbox"
                  checked={settings.holdCtrlVEnabled}
                  onChange={async (e) => {
                    const enabled = e.target.checked;
                    await onSettingsChange({ ...settings, holdCtrlVEnabled: enabled });
                    onNotify(enabled ? "已开启长按 Ctrl+V 呼出面板" : "已关闭长按 Ctrl+V 手势");
                  }}
                  className="accent-[var(--accent)]"
                />
              </div>
            </div>

            {settings.holdCtrlVEnabled && (
              <label className="flex items-center justify-between gap-3 pt-2 border-t border-[var(--border-subtle)] cursor-pointer">
                <div>
                  <div className="text-xs text-[var(--text-primary)]">
                    松开 <kbd className="keycap">Ctrl</kbd> 时立即自动粘贴并关闭（类 Alt+Tab 松手即贴模式）
                  </div>
                  <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                    默认关闭：松开 Ctrl 不会关闭窗口，方便从容浏览并单击/回车确认；开启后松开 Ctrl 直接粘贴高亮项。
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={settings.releaseCtrlToPaste}
                  onChange={async (e) => {
                    const next = e.target.checked;
                    await onSettingsChange({ ...settings, releaseCtrlToPaste: next });
                    onNotify(
                      next
                        ? "已开启「松开 Ctrl 自动粘贴并关闭」"
                        : "已切换为默认模式：松开 Ctrl 保持窗口，单击或回车粘贴关闭"
                    );
                  }}
                  className="accent-[var(--accent)] shrink-0"
                />
              </label>
            )}

            <div className="flex items-center justify-between gap-3 pt-2 border-t border-[var(--border-subtle)]">
              <div>
                <div className="text-xs font-medium text-[var(--text-primary)]">
                  双击 <kbd className="keycap">Ctrl</kbd> 呼出 / 隐藏面板
                </div>
                <div className="text-[11px] text-[var(--text-muted)] mt-0.5">
                  连按两下左/右 Ctrl 呼出面板，不拦截普通粘贴快捷键（自动忽略 Ctrl+C / Ctrl+V 等组合键）。
                </div>
              </div>
              <input
                type="checkbox"
                checked={settings.doubleCtrlEnabled}
                onChange={async (e) => {
                  const enabled = e.target.checked;
                  await onSettingsChange({ ...settings, doubleCtrlEnabled: enabled });
                  onNotify(enabled ? "已开启双击 Ctrl 呼出面板" : "已关闭双击 Ctrl 手势");
                }}
                className="accent-[var(--accent)] shrink-0"
              />
            </div>
          </div>

          <div className="grid grid-cols-2 gap-3 pt-1 text-xs">
            <label className="flex items-center justify-between p-2.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-subtle)] cursor-pointer">
              <span className="text-[var(--text-primary)]">选中条目后自动切回原窗口粘贴</span>
              <input
                type="checkbox"
                checked={settings.autoPasteOnSelect}
                onChange={(e) =>
                  onSettingsChange({ ...settings, autoPasteOnSelect: e.target.checked })
                }
                className="accent-[var(--accent)]"
              />
            </label>

            <label className="flex items-center justify-between p-2.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-subtle)] cursor-pointer">
              <span className="text-[var(--text-primary)]">随 Windows 登录自动后台启动</span>
              <input
                type="checkbox"
                checked={autostart}
                onChange={(e) => handleToggleAutostart(e.target.checked)}
                className="accent-[var(--accent)]"
              />
            </label>

            <label className="flex items-center justify-between p-2.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-subtle)] cursor-pointer col-span-2">
              <span className="text-[var(--text-primary)]">启动时自动收录剪贴板当前已有内容</span>
              <input
                type="checkbox"
                checked={settings.captureOnStartup}
                onChange={(e) =>
                  onSettingsChange({ ...settings, captureOnStartup: e.target.checked })
                }
                className="accent-[var(--accent)]"
              />
            </label>
          </div>

          <div className="grid grid-cols-3 gap-3 pt-1 items-end">
            <div>
              <label className="block text-[11px] text-[var(--text-secondary)] mb-1">
                最大历史保留条数（不含固定项）
              </label>
              <select
                value={settings.maxHistoryItems}
                onChange={(e) =>
                  onSettingsChange({
                    ...settings,
                    maxHistoryItems: Number(e.target.value),
                  })
                }
                className="w-full px-2.5 py-1.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs text-[var(--text-primary)]"
              >
                <option value={200}>200 条</option>
                <option value={500}>500 条</option>
                <option value={1000}>1,000 条</option>
                <option value={3000}>3,000 条</option>
                <option value={0}>不限条数</option>
              </select>
            </div>

            <div>
              <label className="block text-[11px] text-[var(--text-secondary)] mb-1">
                自动过期清理周期（不含固定项）
              </label>
              <select
                value={settings.retentionDays}
                onChange={(e) =>
                  onSettingsChange({
                    ...settings,
                    retentionDays: Number(e.target.value),
                  })
                }
                className="w-full px-2.5 py-1.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs text-[var(--text-primary)]"
              >
                <option value={7}>7 天自动清理</option>
                <option value={30}>30 天自动清理</option>
                <option value={90}>90 天自动清理</option>
                <option value={0}>永久保留</option>
              </select>
            </div>

            <button
              onClick={onClearUnpinned}
              className="px-3 py-1.5 rounded-lg text-xs font-medium bg-red-500/10 hover:bg-red-500/20 text-red-400 border border-red-500/25 transition"
            >
              清空全部未固定历史
            </button>
          </div>
        </section>

        {/* 3. Privacy & Exclusion Rules */}
        <section className="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3">
          <div className="flex items-center justify-between">
            <h3 className="text-xs font-semibold text-[var(--text-primary)] flex items-center gap-2">
              <ShieldCheck className="w-3.5 h-3.5 text-[var(--accent)]" />
              <span>密码管理器防护与排除规则（Rules & Privacy）</span>
            </h3>
            <label className="inline-flex items-center gap-1.5 text-xs text-[var(--text-secondary)] cursor-pointer">
              <input
                type="checkbox"
                checked={settings.honorWindowsPrivacyFlags}
                onChange={(e) =>
                  onSettingsChange({
                    ...settings,
                    honorWindowsPrivacyFlags: e.target.checked,
                  })
                }
                className="accent-[var(--accent)]"
              />
              <span>自动识别 Windows 剪贴板隐私禁录标志位</span>
            </label>
          </div>

          <div className="flex items-center gap-2">
            <input
              value={newRuleName}
              onChange={(e) => setNewRuleName(e.target.value)}
              placeholder="规则名称（如 KeePass / 密钥过滤）"
              className="w-44 px-2.5 py-1.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs text-[var(--text-primary)]"
            />
            <select
              value={newRuleKind}
              onChange={(e) => setNewRuleKind(e.target.value as RuleKind)}
              className="px-2.5 py-1.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs text-[var(--text-primary)]"
            >
              <option value="app_process">按来源进程名 (.exe)</option>
              <option value="content_regex">按正文正则表达式</option>
            </select>
            <input
              value={newRulePattern}
              onChange={(e) => setNewRulePattern(e.target.value)}
              placeholder={
                newRuleKind === "app_process" ? "例如 wechat.exe" : "例如 ^sk-[A-Za-z0-9]{20,}"
              }
              className="flex-1 px-2.5 py-1.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs font-mono text-[var(--text-primary)]"
            />
            <button
              onClick={handleAddRule}
              className="inline-flex items-center gap-1 px-3 py-1.5 rounded-lg text-xs font-semibold bg-[var(--accent)] text-white shrink-0"
            >
              <Plus className="w-3.5 h-3.5" />
              添加规则
            </button>
          </div>

          <div className="space-y-1.5 max-h-44 overflow-y-auto pr-1">
            {rules.map((r) => (
              <div
                key={r.id}
                className="flex items-center justify-between px-3 py-2 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-subtle)] text-xs"
              >
                <div className="flex items-center gap-2.5 min-w-0">
                  <input
                    type="checkbox"
                    checked={r.enabled}
                    onChange={() => handleToggleRule(r)}
                    className="accent-[var(--accent)]"
                  />
                  <span className="font-medium text-[var(--text-primary)]">{r.name}</span>
                  <span className="px-1.5 py-0.5 rounded text-[10px] bg-[var(--bg-elevated)] text-[var(--text-muted)]">
                    {r.ruleKind === "app_process" ? "进程" : "正则"}
                  </span>
                  <code className="font-mono text-[11px] text-[var(--text-secondary)] truncate">
                    {r.pattern}
                  </code>
                </div>
                {!r.isBuiltin && (
                  <button
                    onClick={() => handleDeleteRule(r.id)}
                    className="p-1 text-[var(--text-muted)] hover:text-red-400"
                  >
                    <Trash2 className="w-3.5 h-3.5" />
                  </button>
                )}
              </div>
            ))}
          </div>
        </section>

        {/* 4. BYO-Storage E2E Encrypted Sync */}
        <section className="p-4 rounded-xl bg-[var(--bg-elevated)] border border-[var(--border-subtle)] space-y-3">
          <div className="flex items-center justify-between">
            <h3 className="text-xs font-semibold text-[var(--text-primary)] flex items-center gap-2">
              <Cloud className="w-3.5 h-3.5 text-[var(--accent)]" />
              <span>端到端加密同步（Pinned & Snippets E2EE Sync — Argon2id + AES-256-GCM）</span>
            </h3>
            {settings.lastSyncedAt && (
              <span className="text-[11px] text-[var(--text-muted)]">
                上次同步: {formatRelativeTime(settings.lastSyncedAt)}
              </span>
            )}
          </div>

          <p className="text-[11.5px] text-[var(--text-secondary)] leading-relaxed">
            对标 <code>clipon.</code> 自有存储设计：将固定项（Pinned）与常用片段通过{" "}
            <strong>Argon2id 派生密钥 + AES-256-GCM</strong> 端到端加密为单个{" "}
            <code>clipon-pinned-sync.vault</code> 文件，可指向 OneDrive、Dropbox、坚果云、群晖 Drive
            或局域网共享文件夹实现无第三方账号同步。
          </p>

          <div className="grid grid-cols-12 gap-2">
            <input
              value={syncFolder}
              onChange={(e) => setSyncFolder(e.target.value)}
              placeholder="同步文件夹路径，例如 D:\OneDrive\CliponVault"
              className="col-span-6 px-2.5 py-1.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs font-mono text-[var(--text-primary)]"
            />
            <div className="col-span-4 relative">
              <KeyRound className="w-3.5 h-3.5 text-[var(--text-muted)] absolute left-2.5 top-1/2 -translate-y-1/2" />
              <input
                type="password"
                value={syncPassphrase}
                onChange={(e) => setSyncPassphrase(e.target.value)}
                placeholder="端到端加密主密码"
                className="w-full pl-8 pr-2.5 py-1.5 rounded-lg bg-[var(--bg-panel)] border border-[var(--border-strong)] text-xs text-[var(--text-primary)]"
              />
            </div>
            <button
              onClick={handleRunSync}
              disabled={syncing}
              className="col-span-2 inline-flex items-center justify-center gap-1.5 px-3 py-1.5 rounded-lg text-xs font-semibold bg-[var(--accent)] text-white hover:opacity-90 disabled:opacity-50"
            >
              <RefreshCw className={`w-3.5 h-3.5 ${syncing ? "animate-spin" : ""}`} />
              <span>{syncing ? "同步中" : "立即同步"}</span>
            </button>
          </div>

          {lastSyncResult && (
            <div className="px-3 py-2 rounded-lg bg-emerald-500/10 border border-emerald-500/25 text-[11.5px] text-emerald-300 font-mono">
              已同步至 {lastSyncResult.vaultFilePath}（固定项 {lastSyncResult.syncedPinnedCount}{" "}
              条，常用片段 {lastSyncResult.syncedSnippetsCount} 条，合并新导入{" "}
              {lastSyncResult.importedNewCount} 条）
            </div>
          )}
        </section>
      </div>
    </div>
  );
};
