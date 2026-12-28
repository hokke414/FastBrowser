import type { AppSnapshot, Tab, Workspace } from '../types';
import { displayTabTitle, esc, hostOf } from '../util';
import { icon } from './icons';

function renderTab(tab: Tab, ws: Workspace): string {
  const isActive = ws.activeTabId === tab.id;
  const isSecondary = ws.secondaryTabId === tab.id;
  const sleeping = tab.asleep && !!tab.url;
  const title = displayTabTitle(tab);
  const host = hostOf(tab.url);
  const iconName = sleeping ? 'sleep' : 'globe';
  return `
    <div class="tab-item ${isActive ? 'active' : ''} ${sleeping ? 'sleeping' : ''}" data-action="activate-tab" data-tab-id="${esc(tab.id)}" title="${esc(tab.url || 'New Tab')}">
      <span class="tab-icon">${icon(iconName)}</span>
      <span class="tab-text">
        <span class="tab-title">${esc(title)}</span>
        <span class="tab-host">${esc(isSecondary ? '分割ペイン' : host || '新規タブ')}</span>
      </span>
      ${isSecondary ? `<span class="tab-badge">分割</span>` : ''}
      <button class="tab-close" data-action="close-tab" data-tab-id="${esc(tab.id)}" title="タブを閉じる (Ctrl+W)" aria-label="タブを閉じる">${icon('close')}</button>
    </div>`;
}

export function renderSidebar(state: AppSnapshot): string {
  const ws = state.workspaces.find((w) => w.id === state.activeWorkspaceId);
  const options = state.workspaces
    .map(
      (w) =>
        `<option value="${esc(w.id)}" ${w.id === state.activeWorkspaceId ? 'selected' : ''}>${esc(w.name)} (${w.tabs.length})</option>`,
    )
    .join('');
  const tabs = ws ? ws.tabs.map((tab) => renderTab(tab, ws)).join('') : '';
  return `
    <div class="brand">
      <span class="brand-mark">${icon('bolt')}</span>
      <span class="brand-name">FastBrowser</span>
      <span class="brand-version">v0.1</span>
    </div>
    <div class="workspace-bar">
      <span class="workspace-icon">${icon('workspace')}</span>
      <select id="workspace-select" class="workspace-select" title="ワークスペース切替">${options}</select>
      <button class="icon-btn small" data-action="open-settings" title="ワークスペース管理">${icon('plus')}</button>
    </div>
    <div class="tabs-header">
      <span>タブ</span>
      <span class="tab-count">${ws ? ws.tabs.length : 0}</span>
    </div>
    <div class="tabs-list">${tabs || '<div class="empty-hint">タブはありません</div>'}</div>
    <button class="new-tab-btn" data-action="new-tab">${icon('plus')}<span>新しいタブ</span><kbd>Ctrl+T</kbd></button>
    <div class="sidebar-spacer"></div>
    <div class="sidebar-footer">
      <button class="sidebar-footer-btn" data-action="open-plugins">${icon('plugins')}<span>プラグイン</span>${state.plugins.length ? `<span class="count-pill">${state.plugins.length}</span>` : ''}</button>
      <button class="sidebar-footer-btn" data-action="open-settings">${icon('settings')}<span>設定</span></button>
      <div class="shortcut-hint"><kbd>Ctrl+K</kbd> クイックコマンド</div>
    </div>`;
}
