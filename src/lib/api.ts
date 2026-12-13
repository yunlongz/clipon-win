import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings,
  ClipItem,
  ExclusionRule,
  SnippetItem,
  StackOrder,
  StackState,
  SyncResult,
  VaultStats,
} from "../types/clipon";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export const cliponApi = {
  getClips(search?: string, category?: string, limit = 300): Promise<ClipItem[]> {
    return invoke("get_clips", { search: search || null, category: category || "all", limit });
  },

  getClipFullImage(id: string): Promise<string> {
    return invoke("get_clip_full_image", { id });
  },

  pasteClip(id: string, plainTextOnly = false, overrideText?: string): Promise<void> {
    return invoke("paste_clip", {
      id,
      plainTextOnly,
      overrideText: overrideText ?? null,
    });
  },

  copyClipOnly(id: string, plainTextOnly = false, overrideText?: string): Promise<void> {
    return invoke("copy_clip_only", {
      id,
      plainTextOnly,
      overrideText: overrideText ?? null,
    });
  },

  togglePinClip(id: string): Promise<ClipItem> {
    return invoke("toggle_pin_clip", { id });
  },

  updateClipContent(id: string, content: string): Promise<ClipItem> {
    return invoke("update_clip_content", { id, content });
  },

  deleteClipItem(id: string): Promise<void> {
    return invoke("delete_clip_item", { id });
  },

  clearUnpinnedClips(): Promise<number> {
    return invoke("clear_unpinned_clips");
  },

  createManualClip(text: string, pin = false): Promise<ClipItem> {
    return invoke("create_manual_clip", { text, pin });
  },

  // Paste Stack
  getStackState(): Promise<StackState> {
    return invoke("get_stack_state");
  },

  setStackCollectMode(enabled: boolean): Promise<StackState> {
    return invoke("set_stack_collect_mode", { enabled });
  },

  setStackOrder(order: StackOrder): Promise<StackState> {
    return invoke("set_stack_order", { order });
  },

  pushClipToStack(id: string): Promise<StackState> {
    return invoke("push_clip_to_stack", { id });
  },

  removeStackEntry(entryId: string): Promise<StackState> {
    return invoke("remove_stack_entry", { entryId });
  },

  clearStack(): Promise<StackState> {
    return invoke("clear_stack");
  },

  pasteNextFromStack(): Promise<string | null> {
    return invoke("paste_next_from_stack");
  },

  mergeAndPasteStack(separatorMode: string, clearAfter: boolean): Promise<string> {
    return invoke("merge_and_paste_stack", { separatorMode, clearAfter });
  },

  // Snippets
  getSnippets(search?: string): Promise<SnippetItem[]> {
    return invoke("get_snippets", { search: search || null });
  },

  saveSnippet(snippet: SnippetItem): Promise<SnippetItem> {
    return invoke("save_snippet", { snippet });
  },

  deleteSnippet(id: string): Promise<void> {
    return invoke("delete_snippet_item", { id });
  },

  pasteSnippet(id: string): Promise<string> {
    return invoke("paste_snippet", { id });
  },

  // Rules, Settings, Stats & E2EE Sync
  getExclusionRules(): Promise<ExclusionRule[]> {
    return invoke("get_exclusion_rules");
  },

  saveExclusionRule(rule: ExclusionRule): Promise<ExclusionRule> {
    return invoke("save_exclusion_rule", { rule });
  },

  deleteExclusionRule(id: string): Promise<void> {
    return invoke("delete_exclusion_rule", { id });
  },

  getAppSettings(): Promise<AppSettings> {
    return invoke("get_app_settings");
  },

  updateAppSettings(settings: AppSettings): Promise<AppSettings> {
    return invoke("update_app_settings", { settings });
  },

  getVaultStatistics(): Promise<VaultStats> {
    return invoke("get_vault_statistics");
  },

  runE2eeSync(folderPath: string, passphrase: string): Promise<SyncResult> {
    return invoke("run_e2ee_sync", { folderPath, passphrase });
  },

  hideOverlay(): Promise<void> {
    return invoke("hide_overlay");
  },

  cancelQuickSelect(): Promise<void> {
    return invoke("cancel_quick_select");
  },

  setPreventBlurHide(prevent: boolean): Promise<void> {
    return invoke("set_prevent_blur_hide", { prevent });
  },

  syncPickerIndex(index: number): Promise<void> {
    return invoke("sync_picker_index", { index });
  },

  openUrlInBrowser(url: string): Promise<void> {
    return invoke("open_url_in_browser", { url });
  },
};
