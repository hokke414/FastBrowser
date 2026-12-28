import './styles/main.css';

import { api, onOpenUrl, onPluginDrop, onShortcut, onStateChanged } from './api';
import {
  renderPanes as renderPanesHtml,
  renderPanelHeader,
  renderPanelPlaceholder,
} from './components/content';
import { icon, type IconName } from './components/icons';
import {
  closeModal,
  initModals,
  isModalOpen,
  isPluginsModalOpen,
  openLibrary,
  openPlugins,
  openPreview,
  openQuickCommand,
  openSettings,
  refreshQuickCommand,
  type ModalController,
} from './components/modals';
import { renderSidebar } from './components/sidebar';
import type { AppSnapshot, Bookmark, LayoutRequest, RectSpec } from './types';
import { activeTab, activeWorkspace, comboMatches, displayTabTitle, hostOf } from './util';

const sidebarEl = document.getElementById('sidebar') as HTMLElement;
const paneAreaEl = document.getElementById('pane-area') as HTMLElement;
const panelColumnEl = document.getElementById('panel-column') as HTMLElement;
const panelHeaderEl = document.getElementById('panel-header') as HTMLElement;
const panelSlotEl = document.getElementById('panel-slot') as HTMLElement;
const modalRootEl = document.getElementById('modal-root') as HTMLElement;
const toastRootEl = document.getElementById('toast-root') as HTMLElement;
const urlInputEl = document.getElementById('url-input') as HTMLInputElement;
const urlFormEl = document.getElementById('url-form') as HTMLFormElement;
const urlSecurityEl = document.getElementById('url-security') as HTMLElement;
const btnBack = document.getElementById('btn-back') as HTMLButtonElement;
const btnForward = document.getElementById('btn-forward') as HTMLButtonElement;
const btnReload = document.getElementById('btn-reload') as HTMLButtonElement;
const btnBookmark = document.getElementById('btn-bookmark') as HTMLButtonElement;
const btnSplit = document.getElementById('btn-split') as HTMLButtonElement;
const btnPanel = document.getElementById('btn-panel') as HTMLButtonElement;
const btnLibrary = document.getElementById('btn-library') as HTMLButtonElement;
const btnSettings = document.getElementById('btn-settings') as HTMLButtonElement;

let state: AppSnapshot | null = null;
let bookmarks: Bookmark[] = [];
let contentHiddenByModal = false;
let lastLayoutSig = '';
let layoutFrame: number | null = null;

function errorMessage(err: unknown): string {
  if (typeof err === 'string') return err;
  if (err && typeof err === 'object' && 'message' in err) {
    return String((err as { message: unknown }).message);
  }
  return String(err);
}

function reportError(err: unknown) {
  toast(errorMessage(err), 'error');
}

function toast(message: string, kind: 'info' | 'error' | 'success' = 'info') {
  const el = document.createElement('div');
  el.className = `toast ${kind}`;
  el.textContent = message;
  toastRootEl.appendChild(el);
  window.setTimeout(() => {
    el.classList.add('leaving');
    window.setTimeout(() => el.remove(), 220);
  }, 3200);
}

function syncContentVisibility() {
  const hidden = isModalOpen();
  if (hidden === contentHiddenByModal) return;
  contentHiddenByModal = hidden;
  api.setContentVisible(!hidden).catch(() => {});
}

function computeLayout(): LayoutRequest {
  const round = (v: number) => Math.round(v * 100) / 100;
  const paneSlots = Array.from(document.querySelectorAll<HTMLElement>('.pane-slot'));
  const panes: RectSpec[] = paneSlots.map((el) => {
    const r = el.getBoundingClientRect();
    return {
      x: round(r.left),
      y: round(r.top),
      width: Math.max(0, round(r.width)),
      height: Math.max(0, round(r.height)),
    };
  });
  let panel: RectSpec | null = null;
  const ws = state ? activeWorkspace(state) : undefined;
  if (ws?.panelVisible) {
    const slot = document.getElementById('panel-slot');
    if (slot) {
      const r = slot.getBoundingClientRect();
      if (r.width > 0.5 && r.height > 0.5) {
        panel = {
          x: round(r.left),
          y: round(r.top),
          width: round(r.width),
          height: round(r.height),
        };
      }
    }
  }
  return { panes, panel };
}

function syncLayoutNow() {
  if (!state) return;
  const layout = computeLayout();
  if (!layout.panes.length) return;
  const sig = JSON.stringify(layout);
  if (sig === lastLayoutSig) return;
  lastLayoutSig = sig;
  api.updateLayout(layout).catch(() => {
    lastLayoutSig = '';
  });
}

function scheduleLayoutSync() {
  if (layoutFrame !== null) return;
  layoutFrame = window.requestAnimationFrame(() => {
    layoutFrame = null;
    syncLayoutNow();
  });
}

function renderToolbar() {
  if (!state) return;
  const tab = activeTab(state);
  const ws = activeWorkspace(state);
  const activeUrl = tab?.url ?? '';
  if (document.activeElement !== urlInputEl) {
    urlInputEl.value = activeUrl;
  }
  urlInputEl.placeholder = '検索またはURLを入力 (Ctrl+L)';
  urlSecurityEl.innerHTML = activeUrl.startsWith('https://') ? icon('lock') : icon('globe');
  const canTraverse = !!tab && !!activeUrl && !tab.asleep;
  btnBack.disabled = !canTraverse;
  btnForward.disabled = !canTraverse;
  btnReload.disabled = !tab || !activeUrl;
  const bookmarked = !!activeUrl && bookmarks.some((b) => b.url === activeUrl);
  btnBookmark.innerHTML = icon(bookmarked ? 'starFilled' : 'star');
  btnBookmark.classList.toggle('active', bookmarked);
  btnBookmark.disabled = !activeUrl;
  btnSplit.classList.toggle('active', !!ws?.secondaryTabId);
  btnSplit.disabled = !ws;
  btnPanel.classList.toggle('active', !!ws?.panelVisible);
  btnPanel.disabled = !ws;
  document.title = tab ? `${displayTabTitle(tab)} - FastBrowser` : 'FastBrowser';
}

function renderPanes() {
  if (!state) return;
  const active = document.activeElement as HTMLInputElement | null;
  let focusState: { tabId: string; value: string; start: number | null; end: number | null } | null =
    null;
  if (active && active.classList.contains('newtab-input')) {
    const form = active.closest<HTMLFormElement>('.newtab-search');
    focusState = {
      tabId: form?.dataset.tabId ?? '',
      value: active.value,
      start: active.selectionStart,
      end: active.selectionEnd,
    };
  }
  paneAreaEl.innerHTML = renderPanesHtml(state, bookmarks);
  if (focusState) {
    const form = paneAreaEl.querySelector<HTMLFormElement>(
      `.newtab-search[data-tab-id="${CSS.escape(focusState.tabId)}"]`,
    );
    const input = form?.querySelector<HTMLInputElement>('.newtab-input');
    if (input) {
      input.value = focusState.value;
      input.focus();
      if (focusState.start !== null && focusState.end !== null) {
        input.setSelectionRange(focusState.start, focusState.end);
      }
    }
  }
}

function renderPanel() {
  if (!state) return;
  const ws = activeWorkspace(state);
  const visible = !!ws?.panelVisible;
  panelColumnEl.classList.toggle('hidden', !visible);
  panelHeaderEl.innerHTML = renderPanelHeader(state);
  panelSlotEl.innerHTML = renderPanelPlaceholder(state);
  const select = panelHeaderEl.querySelector<HTMLSelectElement>('#panel-source-select');
  if (select) {
    select.addEventListener('change', () => {
      const value = select.value;
      const pluginId = value.startsWith('plugin:') ? value.slice('plugin:'.length) : null;
      api.setPanelSource(pluginId).catch(reportError);
    });
  }
  panelHeaderEl.querySelectorAll<HTMLElement>('[data-action]').forEach((el) => {
    el.addEventListener('click', () => {
      const action = el.dataset.action;
      if (action) void runAction(action);
    });
  });
  panelSlotEl.querySelectorAll<HTMLElement>('[data-action]').forEach((el) => {
    el.addEventListener('click', () => {
      const action = el.dataset.action;
      if (action) void runAction(action);
    });
  });
}

function renderAll() {
  if (!state) return;
  sidebarEl.innerHTML = renderSidebar(state);
  renderToolbar();
  renderPanes();
  renderPanel();
  scheduleLayoutSync();
  refreshQuickCommand(state);
}

async function refreshBookmarks() {
  try {
    bookmarks = await api.getBookmarks();
    renderAll();
  } catch (err) {
    reportError(err);
  }
}

async function toggleBookmark() {
  if (!state) return;
  const tab = activeTab(state);
  if (!tab || !tab.url) {
    toast('ブックマークできるページが開かれていません', 'error');
    return;
  }
  try {
    const added = await api.toggleBookmark(tab.url, tab.title || hostOf(tab.url));
    await refreshBookmarks();
    toast(added ? 'ブックマークに追加しました' : 'ブックマークを削除しました', 'success');
  } catch (err) {
    reportError(err);
  }
}

async function runAction(action: string, arg?: string) {
  if (!state) return;
  const ws = activeWorkspace(state);
  const tab = activeTab(state);
  switch (action) {
    case 'newTab':
      api.addTab(null, null).catch(reportError);
      break;
    case 'closeTab':
      if (tab) api.closeTab(tab.id).catch(reportError);
      break;
    case 'focusUrl': {
      urlInputEl.focus();
      urlInputEl.select();
      break;
    }
    case 'quickCommand':
      if (!isModalOpen()) openQuickCommand();
      break;
    case 'togglePanel':
      if (ws) api.setPanelVisible(!ws.panelVisible).catch(reportError);
      break;
    case 'toggleSplit':
      api.toggleSplit(null).catch(reportError);
      break;
    case 'reload':
      if (tab?.url) api.tabAction(null, 'reload').catch(reportError);
      break;
    case 'openLibrary':
      if (!isModalOpen()) openLibrary('history');
      break;
    case 'openPlugins':
      if (!isModalOpen()) openPlugins();
      break;
    case 'openSettings':
      if (!isModalOpen()) openSettings();
      break;
    case 'switchWorkspace':
      if (arg) api.setActiveWorkspace(arg).catch(reportError);
      break;
    default:
      break;
  }
}

const controller: ModalController = {
  getState: () => state,
  getBookmarks: () => bookmarks,
  onModalChange: () => syncContentVisibility(),
  toast,
  runAction: (action, arg) => {
    void runAction(action, arg);
  },
  openPreview: (preview, backToPlugins = false) => {
    openPreview(preview, backToPlugins);
  },
};

function bindSidebar() {
  sidebarEl.addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    const actionEl = target.closest<HTMLElement>('[data-action]');
    if (!actionEl) return;
    const action = actionEl.dataset.action;
    if (action === 'activate-tab') {
      const tabId = actionEl.dataset.tabId;
      if (tabId) api.activateTab(tabId).catch(reportError);
    } else if (action === 'close-tab') {
      e.stopPropagation();
      const tabId = actionEl.dataset.tabId;
      if (tabId) api.closeTab(tabId).catch(reportError);
    } else if (action === 'new-tab') {
      api.addTab(null, null).catch(reportError);
    } else if (action === 'open-plugins') {
      openPlugins();
    } else if (action === 'open-settings') {
      openSettings();
    } else if (action === 'open-library') {
      openLibrary('history');
    }
  });
  sidebarEl.addEventListener('change', (e) => {
    const target = e.target as HTMLElement;
    if (target instanceof HTMLSelectElement && target.id === 'workspace-select') {
      api.setActiveWorkspace(target.value).catch(reportError);
    }
  });
}

function bindToolbar() {
  urlFormEl.addEventListener('submit', (e) => {
    e.preventDefault();
    const value = urlInputEl.value.trim();
    if (!value) return;
    urlInputEl.blur();
    api.navigate(null, value).catch((err) => {
      reportError(err);
      if (state) urlInputEl.value = activeTab(state)?.url ?? '';
    });
  });
  urlInputEl.addEventListener('focus', () => urlInputEl.select());
  urlInputEl.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      urlInputEl.value = state ? activeTab(state)?.url ?? '' : '';
      urlInputEl.blur();
    }
  });
  btnBack.addEventListener('click', () => {
    api.tabAction(null, 'back').catch(reportError);
  });
  btnForward.addEventListener('click', () => {
    api.tabAction(null, 'forward').catch(reportError);
  });
  btnReload.addEventListener('click', () => {
    api.tabAction(null, 'reload').catch(reportError);
  });
  btnBookmark.addEventListener('click', () => {
    void toggleBookmark();
  });
  btnSplit.addEventListener('click', () => {
    api.toggleSplit(null).catch(reportError);
  });
  btnPanel.addEventListener('click', () => {
    if (!state) return;
    const ws = activeWorkspace(state);
    if (ws) api.setPanelVisible(!ws.panelVisible).catch(reportError);
  });
  btnLibrary.addEventListener('click', () => openLibrary('history'));
  btnSettings.addEventListener('click', () => openSettings());
}

function bindPaneArea() {
  paneAreaEl.addEventListener('submit', (e) => {
    const form = e.target as HTMLElement;
    if (!form.classList.contains('newtab-search')) return;
    e.preventDefault();
    const tabId = (form as HTMLElement).dataset.tabId ?? '';
    const input = form.querySelector<HTMLInputElement>('.newtab-input');
    const value = input?.value.trim() ?? '';
    if (!value || !tabId) return;
    api.navigate(tabId, value).catch(reportError);
  });
  paneAreaEl.addEventListener('click', (e) => {
    const target = e.target as HTMLElement;
    const actionEl = target.closest<HTMLElement>('[data-action]');
    if (!actionEl) return;
    const action = actionEl.dataset.action;
    if (action === 'activate-tab') {
      const tabId = actionEl.dataset.tabId;
      if (tabId) api.activateTab(tabId).catch(reportError);
    } else if (action === 'wake-tab') {
      const tabId = actionEl.dataset.tabId;
      if (tabId) api.wakeTab(tabId).catch(reportError);
    } else if (action === 'open-url-in-tab') {
      const tabId = actionEl.dataset.tabId;
      const url = actionEl.dataset.url;
      if (tabId && url) api.navigate(tabId, url).catch(reportError);
    }
  });
}

function bindGlobalKeys() {
  window.addEventListener(
    'keydown',
    (e) => {
      if (e.key === 'Escape' && isModalOpen()) {
        e.preventDefault();
        closeModal();
        return;
      }
      if (isModalOpen()) return;
      if (!state) return;
      const shortcuts = state.config.shortcuts ?? {};
      for (const [action, combo] of Object.entries(shortcuts)) {
        if (comboMatches(combo, e)) {
          e.preventDefault();
          e.stopPropagation();
          void runAction(action);
          return;
        }
      }
    },
    true,
  );
}

async function boot() {
  document.querySelectorAll<HTMLElement>('[data-icon]').forEach((el) => {
    const name = el.dataset.icon as IconName | undefined;
    if (name) el.innerHTML = icon(name);
  });
  initModals(modalRootEl, controller);
  bindSidebar();
  bindToolbar();
  bindPaneArea();
  bindGlobalKeys();

  try {
    state = await api.getState();
    bookmarks = await api.getBookmarks();
    renderAll();

    const resizeObserver = new ResizeObserver(() => scheduleLayoutSync());
    resizeObserver.observe(paneAreaEl);
    resizeObserver.observe(panelColumnEl);
    window.addEventListener('resize', scheduleLayoutSync);

    await onStateChanged((next) => {
      state = next;
      renderAll();
    });
    await onShortcut((action) => {
      if (!isModalOpen()) void runAction(action);
    });
    await onOpenUrl((url) => {
      api.addTab(null, url).catch(reportError);
    });
    await onPluginDrop((path) => {
      api
        .stagePluginPath(path)
        .then((preview) => {
          openPreview(preview, isPluginsModalOpen());
        })
        .catch(reportError);
    });

    syncLayoutNow();
    await api.bootstrap();
  } catch (err) {
    console.error(err);
    toast(`初期化に失敗しました: ${errorMessage(err)}`, 'error');
  }
}

void boot();
