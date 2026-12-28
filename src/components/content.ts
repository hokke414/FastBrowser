import type { AppSnapshot, Bookmark, Tab, Workspace } from '../types';
import { displayTabTitle, esc, hostOf } from '../util';
import { icon } from './icons';

function renderNewTab(tabId: string, bookmarks: Bookmark[]): string {
  const shortcuts = bookmarks
    .slice(0, 8)
    .map(
      (b) => `
      <button class="newtab-shortcut" data-action="open-url-in-tab" data-tab-id="${esc(tabId)}" data-url="${esc(b.url)}" title="${esc(b.url)}">
        <span class="newtab-shortcut-icon">${icon('globe')}</span>
        <span class="newtab-shortcut-title">${esc(b.title || hostOf(b.url) || b.url)}</span>
      </button>`,
    )
    .join('');
  return `
    <div class="newtab">
      <div class="newtab-hero">
        <div class="newtab-logo">${icon('bolt')}</div>
        <h1>FastBrowser</h1>
        <p>軽快で、必要なものだけ。</p>
      </div>
      <form class="newtab-search" data-tab-id="${esc(tabId)}">
        <span class="newtab-search-icon">${icon('search')}</span>
        <input class="newtab-input" type="text" placeholder="検索またはURLを入力" autocomplete="off" spellcheck="false" />
        <button type="submit" class="newtab-search-btn">開く</button>
      </form>
      ${
        shortcuts
          ? `<div class="newtab-section-label">ブックマーク</div><div class="newtab-shortcuts">${shortcuts}</div>`
          : `<div class="newtab-empty">ブックマークはまだありません。URLバーの星ボタンで追加できます。</div>`
      }
      <div class="newtab-hints">
        <span><kbd>Ctrl+K</kbd> クイックコマンド</span>
        <span><kbd>Ctrl+L</kbd> URLバー</span>
        <span><kbd>Ctrl+B</kbd> サイドパネル</span>
        <span><kbd>Ctrl+Shift+D</kbd> 2画面分割</span>
      </div>
    </div>`;
}

function renderPane(tab: Tab | undefined, kind: 'primary' | 'secondary', bookmarks: Bookmark[]): string {
  if (!tab) {
    return `
      <div class="pane pane-${kind}">
        <div class="pane-header"><span class="pane-title">タブなし</span></div>
        <div class="pane-slot" id="pane-slot-${kind}"></div>
      </div>`;
  }
  let slotContent = '';
  if (!tab.url) {
    slotContent = renderNewTab(tab.id, bookmarks);
  } else if (tab.asleep) {
    slotContent = `
      <div class="sleeping-placeholder">
        <div class="sleeping-icon">${icon('sleep')}</div>
        <div class="sleeping-title">${esc(displayTabTitle(tab))}</div>
        <div class="sleeping-url">${esc(tab.url)}</div>
        <button class="primary-btn" data-action="wake-tab" data-tab-id="${esc(tab.id)}">タブを復帰</button>
      </div>`;
  }
  const label = kind === 'secondary' ? '分割' : 'アクティブ';
  return `
    <div class="pane pane-${kind}">
      <div class="pane-header" data-action="activate-tab" data-tab-id="${esc(tab.id)}" title="クリックでこのペインをアクティブに">
        <span class="pane-dot ${kind}"></span>
        <span class="pane-title">${esc(displayTabTitle(tab))}</span>
        <span class="pane-url">${esc(hostOf(tab.url))}</span>
        ${tab.asleep && tab.url ? `<span class="pane-sleep-tag">${icon('sleep')} 休止中</span>` : ''}
        <span class="pane-role">${label}</span>
      </div>
      <div class="pane-slot" id="pane-slot-${kind}">${slotContent}</div>
    </div>`;
}

export function renderPanes(state: AppSnapshot, bookmarks: Bookmark[]): string {
  const ws: Workspace | undefined = state.workspaces.find((w) => w.id === state.activeWorkspaceId);
  const primary = ws?.tabs.find((t) => t.id === ws.activeTabId);
  const secondary = ws?.tabs.find((t) => t.id === ws.secondaryTabId);
  return `${renderPane(primary, 'primary', bookmarks)}${secondary ? renderPane(secondary, 'secondary', bookmarks) : ''}`;
}

export function renderPanelHeader(state: AppSnapshot): string {
  const ws = state.workspaces.find((w) => w.id === state.activeWorkspaceId);
  if (!ws) return '';
  const panelPlugins = state.plugins.filter((p) => p.hasPanel);
  const options = [
    `<option value="" ${!ws.panelPluginId ? 'selected' : ''}>Webパネル</option>`,
    ...panelPlugins.map(
      (p) =>
        `<option value="plugin:${esc(p.id)}" ${ws.panelPluginId === p.id ? 'selected' : ''}>${esc(p.name)}</option>`,
    ),
  ].join('');
  const subtitle = ws.panelPluginId
    ? 'プラグインパネル'
    : ws.panelUrl || 'URL未設定';
  return `
    <select id="panel-source-select" class="panel-select" title="パネル切り替え">${options}</select>
    <span class="panel-subtitle" title="${esc(subtitle)}">${esc(subtitle)}</span>
    <button class="icon-btn small" data-action="openSettings" title="WebパネルURLを設定">${icon('settings')}</button>
    <button class="icon-btn small" data-action="togglePanel" title="パネルを閉じる (Ctrl+B)">${icon('close')}</button>`;
}

export function renderPanelPlaceholder(state: AppSnapshot): string {
  const ws = state.workspaces.find((w) => w.id === state.activeWorkspaceId);
  if (!ws) return '';
  if (ws.panelPluginId) {
    const plugin = state.plugins.find(
      (p) => p.id === ws.panelPluginId && p.enabled && p.hasPanel,
    );
    if (!plugin) {
      return `
        <div class="panel-placeholder">
          <div class="panel-placeholder-icon">${icon('plugins')}</div>
          <p>このプラグインパネルは現在利用できません。</p>
          <button class="primary-btn" data-action="openPlugins">プラグイン管理を開く</button>
        </div>`;
    }
    return `<div class="panel-placeholder"><div class="panel-placeholder-icon">${icon('plugins')}</div><p>プラグインパネルを読み込み中...</p></div>`;
  }
  if (!ws.panelUrl) {
    return `
      <div class="panel-placeholder">
        <div class="panel-placeholder-icon">${icon('panel')}</div>
        <p>WebパネルのURLが未設定です。</p>
        <button class="primary-btn" data-action="openSettings">設定からURLを入力</button>
      </div>`;
  }
  return '';
}
