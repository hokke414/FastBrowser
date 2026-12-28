import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type {
  AppSnapshot,
  Bookmark,
  Config,
  HistoryEntry,
  LayoutRequest,
  PluginPreview,
  QuickItem,
} from './types';

export const api = {
  getState: () => invoke<AppSnapshot>('get_state'),
  bootstrap: () => invoke<void>('bootstrap'),
  updateLayout: (layout: LayoutRequest) => invoke<void>('update_layout', { layout }),
  setContentVisible: (visible: boolean) => invoke<void>('set_content_visible', { visible }),
  addTab: (workspaceId: string | null, url: string | null) =>
    invoke<string>('add_tab', { workspaceId, url }),
  closeTab: (tabId: string) => invoke<void>('close_tab', { tabId }),
  activateTab: (tabId: string) => invoke<void>('activate_tab', { tabId }),
  navigate: (tabId: string | null, input: string) =>
    invoke<void>('navigate', { tabId, input }),
  tabAction: (tabId: string | null, action: string) =>
    invoke<void>('tab_action', { tabId, action }),
  sleepTab: (tabId: string) => invoke<void>('sleep_tab', { tabId }),
  wakeTab: (tabId: string) => invoke<void>('wake_tab', { tabId }),
  setActiveWorkspace: (workspaceId: string) =>
    invoke<void>('set_active_workspace', { workspaceId }),
  createWorkspace: (name: string) =>
    invoke<string>('create_workspace', { name }),
  renameWorkspace: (workspaceId: string, name: string) =>
    invoke<void>('rename_workspace', { workspaceId, name }),
  deleteWorkspace: (workspaceId: string) =>
    invoke<void>('delete_workspace', { workspaceId }),
  setWorkspacePanelUrl: (workspaceId: string, url: string) =>
    invoke<void>('set_workspace_panel_url', { workspaceId, url }),
  toggleSplit: (tabId: string | null) =>
    invoke<void>('toggle_split', { tabId }),
  setPanelVisible: (visible: boolean) =>
    invoke<void>('set_panel_visible', { visible }),
  setPanelSource: (pluginId: string | null) =>
    invoke<void>('set_panel_source', { pluginId }),
  getHistory: (limit = 100) => invoke<HistoryEntry[]>('get_history', { limit }),
  getBookmarks: () => invoke<Bookmark[]>('get_bookmarks'),
  toggleBookmark: (url: string, title: string) =>
    invoke<boolean>('toggle_bookmark', { url, title }),
  removeBookmark: (id: number) => invoke<boolean>('remove_bookmark', { id }),
  setConfig: (config: Config) => invoke<void>('set_config', { config }),
  quickSearch: (query: string, limit = 30) =>
    invoke<QuickItem[]>('quick_search', { query, limit }),
  stagePluginPath: (path: string) =>
    invoke<PluginPreview>('stage_plugin_path', { path }),
  stagePluginUrl: (url: string) =>
    invoke<PluginPreview>('stage_plugin_url', { url }),
  stagePluginBytes: (bytes: Uint8Array) =>
    invoke<PluginPreview>('stage_plugin_bytes', bytes),
  confirmPluginInstall: (token: string) =>
    invoke<void>('confirm_plugin_install', { token }),
  cancelPluginStage: (token: string) =>
    invoke<void>('cancel_plugin_stage', { token }),
  setPluginEnabled: (pluginId: string, enabled: boolean) =>
    invoke<void>('set_plugin_enabled', { pluginId, enabled }),
  removePlugin: (pluginId: string) =>
    invoke<void>('remove_plugin', { pluginId }),
  runPluginCommand: (pluginId: string, commandId: string) =>
    invoke<void>('run_plugin_command', { pluginId, commandId }),
};

export async function onStateChanged(cb: (state: AppSnapshot) => void) {
  return listen<AppSnapshot>('browser://state', (event) => cb(event.payload));
}

export async function onShortcut(cb: (action: string) => void) {
  return listen<string>('browser://shortcut', (event) => cb(event.payload));
}

export async function onOpenUrl(cb: (url: string) => void) {
  return listen<string>('browser://open-url', (event) => cb(event.payload));
}

export async function onPluginDrop(cb: (path: string) => void) {
  return listen<string>('browser://plugin-drop', (event) => cb(event.payload));
}
