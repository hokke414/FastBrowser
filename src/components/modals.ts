import { relaunch } from '@tauri-apps/plugin-process';
import { check } from '@tauri-apps/plugin-updater';
import type { Update } from '@tauri-apps/plugin-updater';
import { api } from '../api';
import type {
  AppSnapshot,
  Bookmark,
  Config,
  HistoryEntry,
  PluginInfo,
  PluginPreview,
  QuickItem,
} from '../types';
import { displayTabTitle, esc, formatTime, looksLikeUrlInput } from '../util';
import { icon, type IconName } from './icons';

export interface ModalController {
  getState(): AppSnapshot | null;
  getBookmarks(): Bookmark[];
  onModalChange(): void;
  toast(message: string, kind?: 'info' | 'error' | 'success'): void;
  runAction(action: string, arg?: string): void;
  openPreview(preview: PluginPreview, backToPlugins?: boolean): void;
}

type ModalKind = null | 'quick' | 'library' | 'settings' | 'plugins' | 'preview';

export const PERMISSION_LABELS: Record<string, string> = {
  inject_js: '対象ページへJavaScriptを注入',
  inject_css: '対象ページへCSSを注入',
  block_rules: '一致する通信・遷移をブロック',
  commands: 'クイックコマンドにコマンドを追加',
  panel: 'サイドパネルにHTMLツールを追加',
};

const SHORTCUT_META: Array<[string, string]> = [
  ['newTab', '新しいタブ'],
  ['closeTab', 'タブを閉じる'],
  ['focusUrl', 'URLバーへフォーカス'],
  ['quickCommand', 'クイックコマンド'],
  ['togglePanel', 'サイドパネル切替'],
  ['toggleSplit', '2画面分割切替'],
  ['reload', '再読み込み'],
];

const DEFAULT_SHORTCUTS: Record<string, string> = {
  newTab: 'Ctrl+T',
  closeTab: 'Ctrl+W',
  focusUrl: 'Ctrl+L',
  quickCommand: 'Ctrl+K',
  togglePanel: 'Ctrl+B',
  toggleSplit: 'Ctrl+Shift+D',
  reload: 'Ctrl+R',
};

let root: HTMLElement;
let ctrl: ModalController;
let activeModal: ModalKind = null;
let previewToken: string | null = null;
let pendingUpdate: Update | null = null;

function releasePendingUpdate() {
  if (pendingUpdate) {
    const update = pendingUpdate;
    pendingUpdate = null;
    update.close().catch(() => {});
  }
}

function setActive(kind: ModalKind) {
  activeModal = kind;
  if (!kind) {
    root.innerHTML = '';
  }
  ctrl.onModalChange();
}

export function isModalOpen(): boolean {
  return activeModal !== null;
}

export function isPluginsModalOpen(): boolean {
  return activeModal === 'plugins';
}

export function initModals(el: HTMLElement, controller: ModalController) {
  root = el;
  ctrl = controller;
}

function errorMessage(err: unknown): string {
  if (typeof err === 'string') return err;
  if (err && typeof err === 'object' && 'message' in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

function reportError(err: unknown) {
  ctrl.toast(errorMessage(err), 'error');
}

export function closeModal() {
  if (activeModal === 'preview' && previewToken) {
    const token = previewToken;
    previewToken = null;
    api.cancelPluginStage(token).catch(() => {});
  }
  releasePendingUpdate();
  setActive(null);
}

function modalShell(content: string, kind: ModalKind): string {
  activeModal = kind;
  return `<div class="modal-backdrop" data-backdrop="1">${content}</div>`;
}

function bindBackdropAndClose(container: HTMLElement) {
  const backdrop = container.querySelector<HTMLElement>('[data-backdrop]');
  if (backdrop) {
    backdrop.addEventListener('mousedown', (e) => {
      if (e.target === backdrop) closeModal();
    });
  }
  container.querySelectorAll<HTMLElement>('[data-close-modal]').forEach((el) => {
    el.addEventListener('click', () => closeModal());
  });
}

/* ---------------------------------------------------------------- *
 * Quick Command
 * ---------------------------------------------------------------- */

interface QuickEntry {
  type: 'nav' | 'tab' | 'action' | 'url' | 'plugin';
  title: string;
  subtitle: string;
  icon: IconName;
  badge: string;
  input?: string;
  tabId?: string;
  action?: string;
  arg?: string;
  url?: string;
  pluginId?: string;
  commandId?: string;
}

let quickEntries: QuickEntry[] = [];
let quickIndex = 0;
let quickBackendItems: QuickItem[] = [];
let quickSeq = 0;
let quickDebounce: number | undefined;

const QUICK_ACTIONS: Array<{
  action: string;
  title: string;
  subtitle: string;
  icon: IconName;
  keywords: string;
}> = [
  {
    action: 'newTab',
    title: '新しいタブ',
    subtitle: 'Ctrl+T',
    icon: 'plus',
    keywords: 'new tab 新しい タブ',
  },
  {
    action: 'togglePanel',
    title: 'サイドパネルを切り替え',
    subtitle: 'Ctrl+B',
    icon: 'panel',
    keywords: 'panel サイドパネル 切替 開閉',
  },
  {
    action: 'toggleSplit',
    title: '2画面分割を切り替え',
    subtitle: 'Ctrl+Shift+D',
    icon: 'split',
    keywords: 'split tile 分割 タイリング',
  },
  {
    action: 'openLibrary',
    title: '履歴・ブックマーク',
    subtitle: 'ライブラリ',
    icon: 'library',
    keywords: 'history bookmark 履歴 ブックマーク',
  },
  {
    action: 'openPlugins',
    title: 'プラグイン管理',
    subtitle: 'インストール・ON/OFF',
    icon: 'plugins',
    keywords: 'plugin プラグイン',
  },
  {
    action: 'openSettings',
    title: '設定',
    subtitle: '休止タイマー・検索エンジン・ワークスペース',
    icon: 'settings',
    keywords: 'settings 設定 ワークスペース workspace',
  },
];

function buildQuickEntries(state: AppSnapshot, query: string, backend: QuickItem[]): QuickEntry[] {
  const q = query.trim();
  const lower = q.toLowerCase();
  const entries: QuickEntry[] = [];

  if (q) {
    entries.push({
      type: 'nav',
      title: `「${q}」を開く`,
      subtitle: looksLikeUrlInput(q) ? q : `検索: ${q}`,
      icon: looksLikeUrlInput(q) ? 'globe' : 'search',
      badge: '移動',
      input: q,
    });
  }

  const tabEntries: QuickEntry[] = [];
  for (const ws of state.workspaces) {
    for (const tab of ws.tabs) {
      const title = displayTabTitle(tab);
      const hay = `${title} ${tab.url} ${ws.name}`.toLowerCase();
      if (q && !hay.includes(lower)) continue;
      tabEntries.push({
        type: 'tab',
        title,
        subtitle: `${ws.name} · ${tab.url || '新規タブ'}`,
        icon: tab.asleep && tab.url ? 'sleep' : 'globe',
        badge: 'タブ',
        tabId: tab.id,
      });
    }
  }
  tabEntries.sort((a, b) => {
    const aActive = a.tabId === state.workspaces.find((w) => w.id === state.activeWorkspaceId)?.activeTabId;
    const bActive = b.tabId === state.workspaces.find((w) => w.id === state.activeWorkspaceId)?.activeTabId;
    return Number(bActive) - Number(aActive);
  });
  entries.push(...tabEntries.slice(0, 10));

  for (const action of QUICK_ACTIONS) {
    const hay = `${action.title} ${action.subtitle} ${action.keywords}`.toLowerCase();
    if (q && !hay.includes(lower)) continue;
    entries.push({
      type: 'action',
      title: action.title,
      subtitle: action.subtitle,
      icon: action.icon,
      badge: '操作',
      action: action.action,
    });
  }
  for (const ws of state.workspaces) {
    const hay = `ワークスペース ${ws.name} workspace`.toLowerCase();
    if (q ? !hay.includes(lower) : ws.id !== state.activeWorkspaceId) continue;
    entries.push({
      type: 'action',
      title: `ワークスペース: ${ws.name}`,
      subtitle: `${ws.tabs.length} 個のタブ`,
      icon: 'workspace',
      badge: 'WS',
      action: 'switchWorkspace',
      arg: ws.id,
    });
  }

  for (const item of backend) {
    if (item.kind === 'plugin_command') {
      const sep = item.id.indexOf(':');
      if (sep <= 0) continue;
      entries.push({
        type: 'plugin',
        title: item.title,
        subtitle: `プラグインコマンド · ${item.subtitle}`,
        icon: 'bolt',
        badge: 'プラグイン',
        pluginId: item.id.slice(0, sep),
        commandId: item.id.slice(sep + 1),
      });
    } else if (item.kind === 'bookmark' || item.kind === 'history') {
      entries.push({
        type: 'url',
        title: item.title,
        subtitle: item.subtitle,
        icon: item.kind === 'bookmark' ? 'bookmark' : 'clock',
        badge: item.kind === 'bookmark' ? 'ブックマーク' : '履歴',
        url: item.id,
      });
    }
  }
  return entries;
}

function renderQuickResults(scrollSelected = false) {
  const container = root.querySelector<HTMLElement>('#quick-results');
  if (!container) return;
  if (quickEntries.length === 0) {
    container.innerHTML = `<div class="quick-empty">一致する項目がありません</div>`;
    return;
  }
  if (quickIndex >= quickEntries.length) quickIndex = quickEntries.length - 1;
  if (quickIndex < 0) quickIndex = 0;
  container.innerHTML = quickEntries
    .map(
      (entry, i) => `
      <div class="quick-item ${i === quickIndex ? 'selected' : ''}" data-quick-index="${i}">
        <span class="quick-item-icon">${icon(entry.icon)}</span>
        <span class="quick-item-text">
          <span class="quick-item-title">${esc(entry.title)}</span>
          <span class="quick-item-subtitle">${esc(entry.subtitle)}</span>
        </span>
        <span class="quick-item-badge">${esc(entry.badge)}</span>
      </div>`,
    )
    .join('');
  container.querySelectorAll<HTMLElement>('[data-quick-index]').forEach((el) => {
    el.addEventListener('mousedown', (e) => {
      e.preventDefault();
      const idx = Number(el.dataset.quickIndex);
      quickIndex = idx;
      executeQuickIndex(idx);
    });
  });
  if (scrollSelected) {
    const selected = container.querySelector<HTMLElement>('.quick-item.selected');
    selected?.scrollIntoView({ block: 'nearest' });
  }
}

function refreshQuickFromState() {
  const state = ctrl.getState();
  if (!state || activeModal !== 'quick') return;
  const input = root.querySelector<HTMLInputElement>('#quick-input');
  quickEntries = buildQuickEntries(state, input?.value ?? '', quickBackendItems);
  renderQuickResults();
}

function scheduleQuickBackendSearch(query: string) {
  if (quickDebounce !== undefined) window.clearTimeout(quickDebounce);
  quickDebounce = window.setTimeout(() => {
    quickDebounce = undefined;
    const seq = ++quickSeq;
    api
      .quickSearch(query, 30)
      .then((items) => {
        if (seq !== quickSeq || activeModal !== 'quick') return;
        quickBackendItems = items;
        refreshQuickFromState();
      })
      .catch(() => {});
  }, 80);
}

function executeQuickIndex(idx: number) {
  const entry = quickEntries[idx];
  if (!entry) return;
  closeModal();
  if (entry.type === 'nav') {
    api.navigate(null, entry.input ?? '').catch(reportError);
  } else if (entry.type === 'tab' && entry.tabId) {
    api.activateTab(entry.tabId).catch(reportError);
  } else if (entry.type === 'action' && entry.action) {
    ctrl.runAction(entry.action, entry.arg);
  } else if (entry.type === 'url' && entry.url) {
    api.navigate(null, entry.url).catch(reportError);
  } else if (entry.type === 'plugin' && entry.pluginId && entry.commandId) {
    api.runPluginCommand(entry.pluginId, entry.commandId).catch(reportError);
  }
}

export function openQuickCommand() {
  const state = ctrl.getState();
  if (!state) return;
  if (quickDebounce !== undefined) {
    window.clearTimeout(quickDebounce);
    quickDebounce = undefined;
  }
  quickSeq++;
  quickEntries = [];
  quickBackendItems = [];
  quickIndex = 0;
  const html = modalShell(
    `
    <div class="modal quick-modal" role="dialog" aria-label="クイックコマンド">
      <div class="quick-input-row">
        <span class="quick-input-icon">${icon('search')}</span>
        <input id="quick-input" class="quick-input" type="text" placeholder="タブ検索・URL・ブックマーク・プラグインコマンド..." autocomplete="off" spellcheck="false" />
        <kbd>Esc</kbd>
      </div>
      <div id="quick-results" class="quick-results"></div>
      <div class="quick-footer">
        <span><kbd>↑</kbd><kbd>↓</kbd> 選択</span>
        <span><kbd>Enter</kbd> 実行</span>
        <span><kbd>Esc</kbd> 閉じる</span>
      </div>
    </div>`,
    'quick',
  );
  root.innerHTML = html;
  ctrl.onModalChange();
  const input = root.querySelector<HTMLInputElement>('#quick-input');
  if (input) {
    input.addEventListener('input', () => {
      quickIndex = 0;
      refreshQuickFromState();
      scheduleQuickBackendSearch(input.value);
    });
    input.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        quickIndex = Math.min(quickIndex + 1, Math.max(0, quickEntries.length - 1));
        renderQuickResults(true);
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        quickIndex = Math.max(quickIndex - 1, 0);
        renderQuickResults(true);
      } else if (e.key === 'Enter') {
        e.preventDefault();
        executeQuickIndex(quickIndex);
      }
    });
    input.focus();
  }
  refreshQuickFromState();
  scheduleQuickBackendSearch('');
}

export function refreshQuickCommand(state: AppSnapshot) {
  if (activeModal !== 'quick') return;
  quickEntries = buildQuickEntries(
    state,
    root.querySelector<HTMLInputElement>('#quick-input')?.value ?? '',
    quickBackendItems,
  );
  renderQuickResults();
}

/* ---------------------------------------------------------------- *
 * Library (history / bookmarks)
 * ---------------------------------------------------------------- */

type LibraryTab = 'history' | 'bookmarks';
let libraryTab: LibraryTab = 'history';
let libraryHistory: HistoryEntry[] = [];
let libraryBookmarks: Bookmark[] = [];
let libraryFilter = '';
let libraryLoading = false;

function renderLibraryList() {
  const body = root.querySelector<HTMLElement>('#library-body');
  if (!body) return;
  if (libraryLoading) {
    body.innerHTML = `<div class="modal-loading">読み込み中...</div>`;
    return;
  }
  const q = libraryFilter.trim().toLowerCase();
  if (libraryTab === 'history') {
    const items = libraryHistory.filter(
      (h) => !q || `${h.title} ${h.url}`.toLowerCase().includes(q),
    );
    body.innerHTML = items.length
      ? items
          .map(
            (item) => `
        <button class="library-item" data-open-url="${esc(item.url)}">
          <span class="library-item-icon">${icon('clock')}</span>
          <span class="library-item-text">
            <span class="library-item-title">${esc(item.title || item.url)}</span>
            <span class="library-item-url">${esc(item.url)}</span>
          </span>
          <span class="library-item-time">${esc(formatTime(item.visitedAt))}</span>
        </button>`,
          )
          .join('')
      : `<div class="modal-empty">履歴はありません</div>`;
  } else {
    const items = libraryBookmarks.filter(
      (b) => !q || `${b.title} ${b.url}`.toLowerCase().includes(q),
    );
    body.innerHTML = items.length
      ? items
          .map(
            (item) => `
        <div class="library-item library-bookmark">
          <button class="library-item-main" data-open-url="${esc(item.url)}">
            <span class="library-item-icon">${icon('bookmark')}</span>
            <span class="library-item-text">
              <span class="library-item-title">${esc(item.title || item.url)}</span>
              <span class="library-item-url">${esc(item.url)}</span>
            </span>
          </button>
          <span class="library-item-time">${esc(formatTime(item.createdAt))}</span>
          <button class="icon-btn small danger" data-remove-bookmark="${item.id}" title="ブックマークを削除">${icon('trash')}</button>
        </div>`,
          )
          .join('')
      : `<div class="modal-empty">ブックマークはありません</div>`;
  }
  body.querySelectorAll<HTMLElement>('[data-open-url]').forEach((el) => {
    el.addEventListener('click', () => {
      const url = el.dataset.openUrl;
      if (!url) return;
      closeModal();
      api.navigate(null, url).catch(reportError);
    });
  });
  body.querySelectorAll<HTMLElement>('[data-remove-bookmark]').forEach((el) => {
    el.addEventListener('click', () => {
      const id = Number(el.dataset.removeBookmark);
      api
        .removeBookmark(id)
        .then(() => api.getBookmarks())
        .then((items) => {
          libraryBookmarks = items;
          renderLibraryList();
        })
        .catch(reportError);
    });
  });
}

function loadLibraryData() {
  libraryLoading = true;
  renderLibraryList();
  Promise.all([api.getHistory(200), api.getBookmarks()])
    .then(([history, bookmarks]) => {
      libraryHistory = history;
      libraryBookmarks = bookmarks;
      libraryLoading = false;
      renderLibraryList();
      updateLibraryTabs();
    })
    .catch((err) => {
      libraryLoading = false;
      reportError(err);
    });
}

function updateLibraryTabs() {
  root.querySelectorAll<HTMLElement>('[data-library-tab]').forEach((el) => {
    el.classList.toggle('active', el.dataset.libraryTab === libraryTab);
  });
}

export function openLibrary(tab: LibraryTab = 'history') {
  libraryTab = tab;
  libraryFilter = '';
  libraryHistory = [];
  libraryBookmarks = [];
  const html = modalShell(
    `
    <div class="modal modal-lg" role="dialog" aria-label="履歴とブックマーク">
      <div class="modal-header">
        <div class="modal-title">${icon('library')}<span>ライブラリ</span></div>
        <button class="icon-btn" data-close-modal="1" title="閉じる">${icon('close')}</button>
      </div>
      <div class="library-tabs">
        <button class="library-tab ${libraryTab === 'history' ? 'active' : ''}" data-library-tab="history">${icon('clock')}<span>履歴</span></button>
        <button class="library-tab ${libraryTab === 'bookmarks' ? 'active' : ''}" data-library-tab="bookmarks">${icon('bookmark')}<span>ブックマーク</span></button>
        <input id="library-filter" class="library-filter" type="text" placeholder="絞り込み..." autocomplete="off" />
      </div>
      <div id="library-body" class="library-body"></div>
    </div>`,
    'library',
  );
  root.innerHTML = html;
  ctrl.onModalChange();
  bindBackdropAndClose(root);
  root.querySelectorAll<HTMLElement>('[data-library-tab]').forEach((el) => {
    el.addEventListener('click', () => {
      const next = el.dataset.libraryTab === 'bookmarks' ? 'bookmarks' : 'history';
      libraryTab = next;
      updateLibraryTabs();
      renderLibraryList();
    });
  });
  const filter = root.querySelector<HTMLInputElement>('#library-filter');
  filter?.addEventListener('input', () => {
    libraryFilter = filter.value;
    renderLibraryList();
  });
  loadLibraryData();
}

/* ---------------------------------------------------------------- *
 * Settings
 * ---------------------------------------------------------------- */

async function refreshSettings() {
  try {
    const st = await api.getState();
    mountSettings(st);
  } catch (err) {
    reportError(err);
  }
}

function mountSettings(state: AppSnapshot) {
  releasePendingUpdate();
  const shortcuts = { ...DEFAULT_SHORTCUTS, ...state.config.shortcuts };
  const shortcutRows = SHORTCUT_META.map(
    ([key, label]) => `
      <label class="shortcut-row">
        <span>${esc(label)}</span>
        <input type="text" data-shortcut-key="${esc(key)}" value="${esc(shortcuts[key] ?? '')}" placeholder="Ctrl+..." />
      </label>`,
  ).join('');
  const wsRows = state.workspaces
    .map(
      (ws) => `
      <div class="workspace-manage-row ${ws.id === state.activeWorkspaceId ? 'current' : ''}">
        <div class="workspace-manage-head">
          <span class="workspace-manage-name">${esc(ws.name)}</span>
          ${ws.id === state.activeWorkspaceId ? '<span class="pill active-pill">使用中</span>' : ''}
          <span class="workspace-manage-tabs">${ws.tabs.length} タブ</span>
          <span class="spacer"></span>
          ${
            ws.id !== state.activeWorkspaceId
              ? `<button class="ghost-btn small" data-ws-switch="${esc(ws.id)}">切替</button>`
              : ''
          }
          <button class="icon-btn small danger" data-ws-delete="${esc(ws.id)}" ${state.workspaces.length <= 1 ? 'disabled' : ''} title="削除">${icon('trash')}</button>
        </div>
        <div class="workspace-manage-fields">
          <label class="field compact"><span>名前</span>
            <input type="text" data-ws-name-input="${esc(ws.id)}" value="${esc(ws.name)}" />
            <button class="ghost-btn small" data-ws-rename="${esc(ws.id)}">変更</button>
          </label>
          <label class="field compact"><span>WebパネルURL</span>
            <input type="url" data-ws-panel-input="${esc(ws.id)}" value="${esc(ws.panelUrl)}" placeholder="https://notion.so/..." />
            <button class="ghost-btn small" data-ws-panel-save="${esc(ws.id)}">保存</button>
          </label>
        </div>
      </div>`,
    )
    .join('');
  root.innerHTML = modalShell(
    `
    <div class="modal modal-lg settings-modal" role="dialog" aria-label="設定">
      <div class="modal-header">
        <div class="modal-title">${icon('settings')}<span>設定</span></div>
        <button class="icon-btn" data-close-modal="1" title="閉じる">${icon('close')}</button>
      </div>
      <div class="settings-body">
        <section class="settings-section">
          <h2>ブラウザ設定</h2>
          <div class="field-grid two">
            <label class="field"><span>裏タブ自動休止（秒）</span>
              <input id="cfg-sleep" type="number" min="0" max="86400" value="${state.config.sleepTimeoutSecs}" />
              <small>0 で自動休止を無効化。既定値は 300 秒（5分）です。</small>
            </label>
            <label class="field"><span>検索エンジン URL</span>
              <input id="cfg-search" type="text" value="${esc(state.config.searchEngine)}" placeholder="https://duckduckgo.com/?q={query}" />
              <small><code>{query}</code> を検索語に置換します。</small>
            </label>
          </div>
          <label class="check-row">
            <input id="cfg-sleep-media" type="checkbox" ${state.config.sleepMediaTabs ? 'checked' : ''} />
            <span>裏に回した動画タブを一時停止して休止（メモリ節約）</span>
          </label>
          <small class="check-hint">動画・音声の再生中に別タブへ移動すると、自動で一時停止して WebView を破棄します。戻ったときは再生位置を復元します。</small>
          <div class="field"><span>ショートカット</span>
            <div class="shortcut-grid">${shortcutRows}</div>
            <small>例: <code>Ctrl+T</code>, <code>Ctrl+Shift+D</code>, <code>Alt+Left</code>。変更は次回のページ読み込みから反映されます。</small>
          </div>
          <div class="settings-actions">
            <button id="cfg-save" class="primary-btn">${icon('check')}<span>設定を保存</span></button>
          </div>
        </section>
        <section class="settings-section">
          <h2>アップデート</h2>
          <div class="update-box">
            <div class="update-info">
              <div class="update-title">アプリの更新を確認</div>
              <div class="update-desc">署名付きの最新リリースを確認し、見つかった場合はダウンロードしてインストールします。</div>
            </div>
            <button id="update-check-btn" class="ghost-btn">${icon('reload')}<span>アップデートを確認</span></button>
          </div>
          <div id="update-status" class="update-status hidden"></div>
        </section>
        <section class="settings-section">
          <h2>ワークスペース</h2>
          <div class="workspace-manage-list">${wsRows}</div>
          <div class="workspace-create-row">
            <input id="new-workspace-name" type="text" placeholder="新しいワークスペース名（例: 大学用・開発用）" maxlength="60" />
            <button id="new-workspace-btn" class="ghost-btn">${icon('plus')}<span>作成して切替</span></button>
          </div>
        </section>
      </div>
    </div>`,
    'settings',
  );
  ctrl.onModalChange();
  bindBackdropAndClose(root);

  root.querySelector<HTMLButtonElement>('#cfg-save')?.addEventListener('click', () => {
    const sleep = Number(root.querySelector<HTMLInputElement>('#cfg-sleep')?.value ?? '');
    const sleepMedia = root.querySelector<HTMLInputElement>('#cfg-sleep-media')?.checked ?? true;
    const search = root.querySelector<HTMLInputElement>('#cfg-search')?.value.trim() ?? '';
    const nextShortcuts: Record<string, string> = { ...shortcuts };
    root.querySelectorAll<HTMLInputElement>('[data-shortcut-key]').forEach((input) => {
      const key = input.dataset.shortcutKey;
      if (key) nextShortcuts[key] = input.value.trim();
    });
    const config: Config = {
      sleepTimeoutSecs: Number.isFinite(sleep) ? Math.max(0, Math.floor(sleep)) : 300,
      sleepMediaTabs: sleepMedia,
      searchEngine: search,
      shortcuts: nextShortcuts,
    };
    api
      .setConfig(config)
      .then(() => ctrl.toast('設定を保存しました', 'success'))
      .catch(reportError);
  });

  const updateBtn = root.querySelector<HTMLButtonElement>('#update-check-btn');
  const updateStatus = root.querySelector<HTMLElement>('#update-status');
  if (updateBtn && updateStatus) {
    const resetUpdateBtn = () => {
      updateBtn.disabled = false;
      updateBtn.innerHTML = `${icon('reload')}<span>アップデートを確認</span>`;
    };
    updateBtn.addEventListener('click', async () => {
      releasePendingUpdate();
      updateBtn.disabled = true;
      updateBtn.innerHTML = `${icon('reload')}<span>確認中...</span>`;
      updateStatus.classList.remove('hidden');
      updateStatus.innerHTML = `<span class="update-muted">最新リリースを確認しています...</span>`;
      try {
        const update = await check();
        if (!update) {
          updateStatus.innerHTML = `<span class="update-ok">${icon('check')}<span>最新バージョンです。</span></span>`;
          resetUpdateBtn();
          return;
        }
        pendingUpdate = update;
        updateStatus.innerHTML = `
          <div class="update-found">
            <div class="update-found-head">${icon('bolt')}<span><strong>v${esc(update.version)}</strong> が利用可能です</span></div>
            ${update.currentVersion ? `<div class="update-muted">現在のバージョン: v${esc(update.currentVersion)}</div>` : ''}
            ${update.body ? `<div class="update-notes">${esc(update.body)}</div>` : ''}
            <div id="update-progress" class="update-muted"></div>
            <div class="update-actions">
              <button id="update-install-btn" class="primary-btn">${icon('download')}<span>ダウンロードしてインストール</span></button>
            </div>
          </div>`;
        resetUpdateBtn();
        const installBtn = updateStatus.querySelector<HTMLButtonElement>('#update-install-btn');
        const progressEl = updateStatus.querySelector<HTMLElement>('#update-progress');
        installBtn?.addEventListener('click', async () => {
          if (!pendingUpdate) return;
          installBtn.disabled = true;
          installBtn.innerHTML = `<span>ダウンロード中...</span>`;
          let downloaded = 0;
          let contentLength: number | undefined;
          const renderProgress = (suffix = '') => {
            if (!progressEl) return;
            if (contentLength && contentLength > 0) {
              const pct = Math.min(100, Math.round((downloaded / contentLength) * 100));
              progressEl.textContent = `ダウンロード中... ${pct}%（${(downloaded / 1024 / 1024).toFixed(1)} / ${(contentLength / 1024 / 1024).toFixed(1)} MB）${suffix}`;
            } else {
              progressEl.textContent = `ダウンロード中... ${(downloaded / 1024 / 1024).toFixed(1)} MB${suffix}`;
            }
          };
          try {
            await pendingUpdate.downloadAndInstall((event) => {
              if (event.event === 'Started') {
                contentLength = event.data.contentLength;
                renderProgress();
              } else if (event.event === 'Progress') {
                downloaded += event.data.chunkLength;
                renderProgress();
              } else if (event.event === 'Finished') {
                if (progressEl) progressEl.textContent = 'ダウンロード完了。インストールしています...';
              }
            });
            pendingUpdate = null;
            if (progressEl) progressEl.textContent = 'インストール完了。アプリを再起動します...';
            ctrl.toast('アップデートをインストールしました', 'success');
            await relaunch();
          } catch (err) {
            reportError(err);
            if (progressEl) progressEl.textContent = `更新に失敗しました: ${errorMessage(err)}`;
            installBtn.disabled = false;
            installBtn.innerHTML = `${icon('download')}<span>再試行</span>`;
          }
        });
      } catch (err) {
        updateStatus.innerHTML = `<span class="update-error">${icon('close')}<span>更新を確認できませんでした: ${esc(errorMessage(err))}</span></span>`;
        resetUpdateBtn();
      }
    });
  }

  root.querySelector<HTMLButtonElement>('#new-workspace-btn')?.addEventListener('click', () => {
    const input = root.querySelector<HTMLInputElement>('#new-workspace-name');
    const name = input?.value.trim() ?? '';
    if (!name) {
      ctrl.toast('ワークスペース名を入力してください', 'error');
      return;
    }
    api
      .createWorkspace(name)
      .then(() => {
        ctrl.toast(`ワークスペース「${name}」を作成しました`, 'success');
        return refreshSettings();
      })
      .catch(reportError);
  });

  root.querySelectorAll<HTMLElement>('[data-ws-switch]').forEach((el) => {
    el.addEventListener('click', () => {
      const id = el.dataset.wsSwitch;
      if (!id) return;
      api
        .setActiveWorkspace(id)
        .then(() => refreshSettings())
        .catch(reportError);
    });
  });

  root.querySelectorAll<HTMLElement>('[data-ws-rename]').forEach((el) => {
    el.addEventListener('click', () => {
      const id = el.dataset.wsRename;
      if (!id) return;
      const input = root.querySelector<HTMLInputElement>(`[data-ws-name-input="${CSS.escape(id)}"]`);
      const name = input?.value.trim() ?? '';
      if (!name) {
        ctrl.toast('名前を入力してください', 'error');
        return;
      }
      api
        .renameWorkspace(id, name)
        .then(() => refreshSettings())
        .catch(reportError);
    });
  });

  root.querySelectorAll<HTMLElement>('[data-ws-panel-save]').forEach((el) => {
    el.addEventListener('click', () => {
      const id = el.dataset.wsPanelSave;
      if (!id) return;
      const input = root.querySelector<HTMLInputElement>(
        `[data-ws-panel-input="${CSS.escape(id)}"]`,
      );
      api
        .setWorkspacePanelUrl(id, input?.value.trim() ?? '')
        .then(() => {
          ctrl.toast('WebパネルURLを保存しました', 'success');
          return refreshSettings();
        })
        .catch(reportError);
    });
  });

  root.querySelectorAll<HTMLElement>('[data-ws-delete]').forEach((el) => {
    el.addEventListener('click', () => {
      const id = el.dataset.wsDelete;
      if (!id) return;
      const target = state.workspaces.find((w) => w.id === id);
      if (!window.confirm(`ワークスペース「${target?.name ?? ''}」とそのタブを削除しますか？`)) {
        return;
      }
      api
        .deleteWorkspace(id)
        .then(() => refreshSettings())
        .catch(reportError);
    });
  });
}

export function openSettings() {
  root.innerHTML = modalShell(
    `<div class="modal modal-lg"><div class="modal-loading">読み込み中...</div></div>`,
    'settings',
  );
  ctrl.onModalChange();
  refreshSettings();
}

/* ---------------------------------------------------------------- *
 * Plugins
 * ---------------------------------------------------------------- */

function permissionBadges(permissions: string[]): string {
  if (!permissions.length) return `<span class="muted">なし</span>`;
  return permissions
    .map(
      (p) =>
        `<span class="perm-badge" title="${esc(PERMISSION_LABELS[p] ?? p)}"><code>${esc(p)}</code><span>${esc(PERMISSION_LABELS[p] ?? p)}</span></span>`,
    )
    .join('');
}

function pluginCard(plugin: PluginInfo): string {
  return `
    <div class="plugin-card ${plugin.enabled ? 'enabled' : 'disabled'}">
      <div class="plugin-card-head">
        <div class="plugin-title-wrap">
          <span class="plugin-icon">${icon('plugins')}</span>
          <div>
            <div class="plugin-name">${esc(plugin.name)} <span class="plugin-version">v${esc(plugin.version)}</span></div>
            <div class="plugin-id">${esc(plugin.id)}</div>
          </div>
        </div>
        <label class="switch" title="ON/OFF">
          <input type="checkbox" data-plugin-toggle="${esc(plugin.id)}" ${plugin.enabled ? 'checked' : ''} />
          <span class="switch-track"></span>
        </label>
      </div>
      ${plugin.description ? `<p class="plugin-desc">${esc(plugin.description)}</p>` : ''}
      <div class="plugin-meta">
        <div class="plugin-meta-row"><span class="meta-label">権限</span><div class="badge-list">${permissionBadges(plugin.permissions)}</div></div>
        <div class="plugin-meta-row"><span class="meta-label">対象</span><div class="match-list">${plugin.matches.length ? plugin.matches.map((m) => `<code>${esc(m)}</code>`).join('') : '<span class="muted">指定なし</span>'}</div></div>
        ${
          plugin.commands.length
            ? `<div class="plugin-meta-row"><span class="meta-label">コマンド</span><div class="match-list">${plugin.commands.map((c) => `<span class="cmd-chip">${esc(c.title)}</span>`).join('')}</div></div>`
            : ''
        }
        ${plugin.hasPanel ? `<div class="plugin-meta-row"><span class="meta-label">パネル</span><div class="match-list"><span class="cmd-chip">サイドパネル対応</span></div></div>` : ''}
      </div>
      <div class="plugin-card-actions">
        <button class="ghost-btn small danger" data-plugin-remove="${esc(plugin.id)}">${icon('trash')}<span>削除</span></button>
      </div>
    </div>`;
}

function mountPlugins(state: AppSnapshot) {
  const cards = state.plugins.length
    ? state.plugins.map(pluginCard).join('')
    : `<div class="modal-empty">インストールされているプラグインはありません。<br />下のURL入力、ファイル選択、または <code>.kplug</code> のドラッグ＆ドロップで追加できます。</div>`;
  root.innerHTML = modalShell(
    `
    <div class="modal modal-lg plugins-modal" role="dialog" aria-label="プラグイン管理">
      <div class="modal-header">
        <div class="modal-title">${icon('plugins')}<span>プラグイン管理</span></div>
        <button class="icon-btn" data-close-modal="1" title="閉じる">${icon('close')}</button>
      </div>
      <div class="plugins-body">
        <section class="plugin-install">
          <h2>プラグインを追加</h2>
          <div class="plugin-install-row">
            <div class="url-install">
              <input id="plugin-url-input" type="url" placeholder="https://example.com/plugin.kplug" />
              <button id="plugin-url-install" class="primary-btn">${icon('link')}<span>URLから取得</span></button>
            </div>
            <input id="plugin-file-input" type="file" accept=".kplug" hidden />
            <button id="plugin-file-btn" class="ghost-btn">${icon('file')}<span>ファイルを選択</span></button>
          </div>
          <p class="install-hint">${icon('upload')} <code>.kplug</code> ファイルをウィンドウへドラッグ＆ドロップしても追加できます。導入前に権限と対象ドメインを確認します。</p>
        </section>
        <section class="plugin-list-section">
          <h2>インストール済み <span class="count-pill">${state.plugins.length}</span></h2>
          <div class="plugin-list">${cards}</div>
        </section>
      </div>
    </div>`,
    'plugins',
  );
  ctrl.onModalChange();
  bindBackdropAndClose(root);

  const urlInput = root.querySelector<HTMLInputElement>('#plugin-url-input');
  const urlBtn = root.querySelector<HTMLButtonElement>('#plugin-url-install');
  urlBtn?.addEventListener('click', () => {
    const url = urlInput?.value.trim() ?? '';
    if (!url) {
      ctrl.toast('プラグインのURLを入力してください', 'error');
      return;
    }
    urlBtn.disabled = true;
    urlBtn.innerHTML = `<span>取得中...</span>`;
    api
      .stagePluginUrl(url)
      .then((preview) => {
        previewToken = preview.token;
        ctrl.openPreview(preview, true);
      })
      .catch((err) => {
        reportError(err);
        urlBtn.disabled = false;
        urlBtn.innerHTML = `${icon('link')}<span>URLから取得</span>`;
      });
  });

  const fileInput = root.querySelector<HTMLInputElement>('#plugin-file-input');
  root.querySelector<HTMLButtonElement>('#plugin-file-btn')?.addEventListener('click', () => {
    fileInput?.click();
  });
  fileInput?.addEventListener('change', () => {
    const file = fileInput.files?.[0];
    if (!file) return;
    if (file.size > 10 * 1024 * 1024) {
      ctrl.toast('プラグインファイルが大きすぎます（最大10MB）', 'error');
      fileInput.value = '';
      return;
    }
    file
      .arrayBuffer()
      .then((buf) => api.stagePluginBytes(new Uint8Array(buf)))
      .then((preview) => {
        previewToken = preview.token;
        ctrl.openPreview(preview, true);
      })
      .catch(reportError)
      .finally(() => {
        fileInput.value = '';
      });
  });

  root.querySelectorAll<HTMLInputElement>('[data-plugin-toggle]').forEach((checkbox) => {
    checkbox.addEventListener('change', () => {
      const id = checkbox.dataset.pluginToggle;
      if (!id) return;
      api
        .setPluginEnabled(id, checkbox.checked)
        .then(() => api.getState())
        .then((st) => mountPlugins(st))
        .catch((err) => {
          reportError(err);
          return api.getState().then((st) => mountPlugins(st));
        });
    });
  });

  root.querySelectorAll<HTMLElement>('[data-plugin-remove]').forEach((btn) => {
    btn.addEventListener('click', () => {
      const id = btn.dataset.pluginRemove;
      if (!id) return;
      const plugin = state.plugins.find((p) => p.id === id);
      if (!window.confirm(`プラグイン「${plugin?.name ?? id}」を削除しますか？`)) return;
      api
        .removePlugin(id)
        .then(() => {
          ctrl.toast('プラグインを削除しました', 'success');
          return api.getState();
        })
        .then((st) => mountPlugins(st))
        .catch(reportError);
    });
  });
}

export function openPlugins() {
  root.innerHTML = modalShell(
    `<div class="modal modal-lg"><div class="modal-loading">読み込み中...</div></div>`,
    'plugins',
  );
  ctrl.onModalChange();
  api
    .getState()
    .then((st) => mountPlugins(st))
    .catch(reportError);
}

/* ---------------------------------------------------------------- *
 * Plugin install preview
 * ---------------------------------------------------------------- */

export function openPreview(preview: PluginPreview, backToPlugins = false) {
  previewToken = preview.token;
  const commands = preview.commands.length
    ? `<div class="preview-block"><h3>追加されるコマンド</h3><ul class="preview-list">${preview.commands.map((c) => `<li><span class="cmd-chip">${esc(c.title)}</span> <code>${esc(c.id)}</code></li>`).join('')}</ul></div>`
    : '';
  root.innerHTML = modalShell(
    `
    <div class="modal preview-modal" role="dialog" aria-label="プラグイン導入の確認">
      <div class="modal-header">
        <div class="modal-title">${icon('plugins')}<span>プラグイン導入の確認</span></div>
        <button class="icon-btn" data-preview-close="1" title="キャンセル">${icon('close')}</button>
      </div>
      <div class="preview-body">
        <div class="preview-plugin-head">
          <span class="plugin-icon large">${icon('plugins')}</span>
          <div>
            <h2>${esc(preview.name)} <span class="plugin-version">v${esc(preview.version)}</span></h2>
            <div class="plugin-id">${esc(preview.id)}</div>
            ${preview.description ? `<p class="plugin-desc">${esc(preview.description)}</p>` : ''}
          </div>
        </div>
        <div class="preview-block">
          <h3>要求される権限</h3>
          <div class="preview-permissions">
            ${
              preview.permissions.length
                ? preview.permissions
                    .map(
                      (p) => `
                  <div class="preview-permission">
                    <span class="perm-icon">${icon('check')}</span>
                    <div><code>${esc(p)}</code><span>${esc(PERMISSION_LABELS[p] ?? p)}</span></div>
                  </div>`,
                    )
                    .join('')
                : '<span class="muted">特別な権限は要求されません</span>'
            }
          </div>
        </div>
        <div class="preview-block">
          <h3>対象ドメイン・URLパターン</h3>
          <div class="match-list">
            ${
              preview.matches.length
                ? preview.matches.map((m) => `<code>${esc(m)}</code>`).join('')
                : '<span class="muted">指定なし</span>'
            }
          </div>
        </div>
        ${commands}
        <div class="warning-box">${icon('bolt')}<span>信頼できる提供元のプラグインファイルのみインストールしてください。プラグインは対象ページ上でJavaScript/CSSを実行できます。</span></div>
      </div>
      <div class="modal-actions">
        <button id="preview-cancel" class="ghost-btn">キャンセル</button>
        <button id="preview-install" class="primary-btn">${icon('check')}<span>許可してインストール</span></button>
      </div>
    </div>`,
    'preview',
  );
  ctrl.onModalChange();
  const backTo = () => {
    previewToken = null;
    if (backToPlugins) openPlugins();
    else closeModal();
  };
  const cancel = () => {
    const token = previewToken;
    previewToken = null;
    if (token) api.cancelPluginStage(token).catch(() => {});
    backTo();
  };
  root.querySelector<HTMLElement>('[data-preview-close]')?.addEventListener('click', cancel);
  root.querySelector<HTMLElement>('[data-backdrop]')?.addEventListener('mousedown', (e) => {
    if ((e.target as HTMLElement).dataset.backdrop) cancel();
  });
  root.querySelector<HTMLButtonElement>('#preview-cancel')?.addEventListener('click', cancel);
  const installBtn = root.querySelector<HTMLButtonElement>('#preview-install');
  installBtn?.addEventListener('click', () => {
    const token = previewToken;
    if (!token) return;
    installBtn.disabled = true;
    installBtn.innerHTML = '<span>インストール中...</span>';
    api
      .confirmPluginInstall(token)
      .then(() => {
        previewToken = null;
        ctrl.toast(`プラグイン「${preview.name}」をインストールしました`, 'success');
        backTo();
      })
      .catch((err) => {
        reportError(err);
        installBtn.disabled = false;
        installBtn.innerHTML = `${icon('check')}<span>許可してインストール</span>`;
      });
  });
}
