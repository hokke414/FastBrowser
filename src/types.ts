export interface Tab {
  id: string;
  url: string;
  title: string;
  asleep: boolean;
  scrollY: number;
  lastActiveAt: number;
}

export interface Workspace {
  id: string;
  name: string;
  panelUrl: string;
  panelVisible: boolean;
  panelPluginId: string | null;
  activeTabId: string | null;
  secondaryTabId: string | null;
  tabs: Tab[];
}

export interface Config {
  sleepTimeoutSecs: number;
  sleepMediaTabs: boolean;
  searchEngine: string;
  shortcuts: Record<string, string>;
}

export interface PluginCommandSummary {
  id: string;
  title: string;
}

export interface PluginInfo {
  id: string;
  name: string;
  version: string;
  description: string;
  permissions: string[];
  matches: string[];
  enabled: boolean;
  hasPanel: boolean;
  commands: PluginCommandSummary[];
}

export interface AppSnapshot {
  workspaces: Workspace[];
  activeWorkspaceId: string;
  config: Config;
  plugins: PluginInfo[];
}

export interface RectSpec {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface LayoutRequest {
  panes: RectSpec[];
  panel: RectSpec | null;
}

export interface HistoryEntry {
  id: number;
  url: string;
  title: string;
  visitedAt: number;
}

export interface Bookmark {
  id: number;
  url: string;
  title: string;
  createdAt: number;
}

export interface QuickItem {
  kind: string;
  id: string;
  title: string;
  subtitle: string;
}

export interface PluginPreview {
  token: string;
  id: string;
  name: string;
  version: string;
  description: string;
  permissions: string[];
  matches: string[];
  commands: PluginCommandSummary[];
}
