import type { Tab, Workspace } from './types';

export function esc(value: unknown): string {
  return String(value ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

export function hostOf(url: string): string {
  if (!url) return '';
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
}

export function displayTabTitle(tab: Tab): string {
  if (tab.title.trim()) return tab.title.trim();
  if (!tab.url) return 'New Tab';
  return hostOf(tab.url);
}

export function activeWorkspace(state: { workspaces: Workspace[]; activeWorkspaceId: string }): Workspace | undefined {
  return state.workspaces.find((w) => w.id === state.activeWorkspaceId);
}

export function activeTab(state: { workspaces: Workspace[]; activeWorkspaceId: string }): Tab | undefined {
  const ws = activeWorkspace(state);
  if (!ws) return undefined;
  return ws.tabs.find((t) => t.id === ws.activeTabId);
}

export function secondaryTab(state: { workspaces: Workspace[]; activeWorkspaceId: string }): Tab | undefined {
  const ws = activeWorkspace(state);
  if (!ws || !ws.secondaryTabId) return undefined;
  return ws.tabs.find((t) => t.id === ws.secondaryTabId);
}

export function formatTime(unixSecs: number): string {
  if (!unixSecs) return '';
  const d = new Date(unixSecs * 1000);
  const now = new Date();
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();
  if (sameDay) {
    return d.toLocaleTimeString('ja-JP', { hour: '2-digit', minute: '2-digit' });
  }
  return d.toLocaleString('ja-JP', {
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}

export function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export function looksLikeUrlInput(value: string): boolean {
  const v = value.trim();
  if (!v) return false;
  if (/^https?:\/\//i.test(v)) return true;
  if (/^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i.test(v)) return true;
  return /^[^\s]+\.[a-z]{2,}(:\d+)?(\/.*)?$/i.test(v);
}

/** Match a shortcut string like "Ctrl+Shift+D" against a KeyboardEvent. */
export function comboMatches(combo: string, e: KeyboardEvent): boolean {
  const parts = combo
    .split('+')
    .map((s) => s.trim())
    .filter(Boolean);
  if (parts.length === 0) return false;
  const key = parts[parts.length - 1];
  let ctrl = false;
  let shift = false;
  let alt = false;
  let meta = false;
  for (const mod of parts.slice(0, -1)) {
    const m = mod.toLowerCase();
    if (m === 'ctrl' || m === 'control') ctrl = true;
    else if (m === 'shift') shift = true;
    else if (m === 'alt' || m === 'option') alt = true;
    else if (m === 'meta' || m === 'cmd' || m === 'command' || m === 'super') meta = true;
  }
  if (!!e.ctrlKey !== ctrl || !!e.shiftKey !== shift || !!e.altKey !== alt || !!e.metaKey !== meta) {
    return false;
  }
  if (key.length === 1) return e.key.toUpperCase() === key.toUpperCase();
  return e.key.toLowerCase() === key.toLowerCase();
}
