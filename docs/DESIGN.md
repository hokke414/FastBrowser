# 超軽量カスタムブラウザ（仮称：FastBrowser）v0.1 設計書

> 原本: Notion「超軽量カスタムブラウザ（仮称：FastBrowser）v0.1 設計書」（2026-12-28 更新）
> 本文書は原本の要点を実装の Source of Truth として保持し、実装上の差分・制限を末尾に記録するものです。

## 0. 一言コンセプト

Vivaldi の強みである「縦タブ・ワークスペース・サイドパネル・画面分割・クイックコマンド」だけを厳選し、**Chromium 本体を同梱しない Tauri v2 + OS 標準 WebView** 構成で超軽量に再構築する。Chrome 拡張互換は切り捨て、必要な機能だけを単一ファイルで導入できる独自プラグイン機構を備える。

## 1. 概要・課題・完成条件（β）

### 1.1 解決したい課題

- 8GB RAM の Windows 環境で既存 Chromium 系ブラウザ（Vivaldi 含む）の常駐メモリが重い
- メール・カレンダー・RSS・同期・AI など使わない全部入り機能が常駐する
- 自分専用の連携機能やサイト改造を手軽に差し込みたい

### 1.2 完成条件（検証可能）

1. Windows 11 PC に生成した `.exe` または `.msi` インストーラーから導入・起動できる
2. 縦タブ・URL バー・複数タブ切替・裏タブの自動アンロード（一定時間未操作で WebView 破棄、再選択時に復帰）が動作する
3. ワークスペース切替・サイドパネル（Web パネル）・2 画面分割・クイックコマンド（`Ctrl+K`）が動作する
4. 独自プラグインファイル（`.kplug`、中身は ZIP）をドラッグ＆ドロップまたは URL 指定で導入し、`plugin.json` に従って JS/CSS 注入と URL ブロックを ON/OFF できる
5. 10 タブ開いて 9 タブが休止状態のとき、同条件の Vivaldi よりメモリ消費を明確に抑えられる（目標 300MB 以下）

## 2. 設計原則

1. **Chromium 非同梱**：OS 標準の WebView（Windows は WebView2、将来 macOS 対応時は WKWebView）を借り、配布サイズと常駐メモリを最小化する
2. **メモリ最優先のタブ管理**：裏に回ったタブや別ワークスペースのタブは、URL・タイトル・スクロール位置だけ残して WebView を破棄する
3. **プラグインは単一ファイル・最小権限**：Chrome 拡張互換は追わず、マニフェスト＋軽量スクリプト＋URL ブロック規則のシンプルな形式に絞る
4. **開発とビルドの役割分離**：コード編集・テストは `home-server`（Linux）で行い、Windows インストーラー生成は GitHub Actions（`windows-latest`）で行う

## 3. システム構成と開発・配布フロー

### 3.1 アプリ内部構成

- **UI WebView（軽量フロント）**：縦タブ・ワークスペース・URL バー・クイックコマンドを描画（Vanilla TS + Vite）
- **Rust コア（Tauri v2）**：マルチ WebView 制御、裏タブ自動破棄タイマー、プラグインローダー、URL ブロック、ローカル設定永続化
- **コンテンツ WebView 群（OS 標準 WebView2）**：アクティブタブ、2 画面分割ペイン、サイドパネル（Web パネル / プラグインパネル）

Tauri v2 の `unstable` 機能である multiwebview API（`Window::add_child` + `WebviewBuilder`）を使い、1 つのネイティブウィンドウ内に UI WebView と複数のコンテンツ WebView を重ねて配置しています。

- UI WebView: ラベル `ui`。ウィンドウ全面を覆い、`auto_resize` で追従。
- コンテンツ WebView: ラベル `tab-<tab_id>-<generation>`。フロントエンドが `update_layout` で通知するペイン矩形に `set_bounds` で配置。
- サイドパネル WebView: ラベル `panel-<generation>`。Web パネル URL またはプラグインのパネル HTML。
- モーダル表示中は `set_content_visible(false)` でネイティブ WebView を隠し、UI のモーダルを前面に出す。

### 3.2 home-server 開発 → Windows インストーラー配布フロー

```txt
Windows PC ──(SSH)──▶ home-server (Linux: コード編集 / cargo test / git push)
                          │
                     (git push / tag / workflow_dispatch)
                          ▼
                   GitHub Actions (windows-latest: npm run build:win)
                          │
                 (Release / Artifact DL)
                          ▼
                   Windows PC (.exe / .msi インストーラー導入)
```

## 4. 機能範囲（β・将来・やらないこと）

| 区分 | 対象機能 | 実装状況 |
| --- | --- | --- |
| β（Phase 1） | 縦タブ・URL バー・履歴・ブックマーク | 実装済み。`Ctrl+T` / `Ctrl+W` / `Ctrl+L` 標準対応 |
| β（Phase 1） | 裏タブ自動アンロード（スリープ） | 実装済み。既定 300 秒、設定変更可（0 で無効） |
| β（Phase 2） | ワークスペース切替 | 実装済み。非アクティブ WS は一括休止 |
| β（Phase 2） | サイドパネル（Web パネル） | 実装済み。`Ctrl+B` で開閉、URL は設定画面で変更 |
| β（Phase 2） | 2 画面分割（タイリング） | 実装済み。`Ctrl+Shift+D` |
| β（Phase 2） | クイックコマンド（`Ctrl+K`） | 実装済み。タブ検索・URL 移動・ブックマーク・履歴・プラグインコマンド・操作 |
| β（Phase 3） | 独自プラグイン導入・管理 | 実装済み。`.kplug` の D&D / URL / ファイル選択、権限確認、ON/OFF、削除 |
| β（追加） | Tauri Updater（署名付き自動更新） | 実装済み。設定画面から確認・インストール・再起動。GitHub Actions で `latest.json` / `.sig` を生成 |
| 【将来】 | macOS 向け `.dmg` ビルド対応 | 未実装（同じ Tauri コードで対応可能な構成） |
| 【将来】 | マウスジェスチャー・プロファイル分離 | 未実装 |
| やらないこと | Chrome 拡張（`.crx`）互換 | 対象外 |
| やらないこと | メール・カレンダー・RSS・クラウド同期 | 対象外 |

## 5. 独自プラグイン仕様（`.kplug`）

ZIP アーカイブに拡張子 `.kplug` を付けた単一ファイル。ブラウザへのドラッグ＆ドロップ、プラグイン管理画面からの URL 指定またはファイル選択でステージングされ、内容確認・ユーザーの明示的な許可後に `plugins/<id>/` へ展開・有効化されます。

### 5.1 `plugin.json` スキーマ例

```json
{
  "id": "simple-adblock",
  "name": "Simple Ad Blocker",
  "version": "0.1.0",
  "description": "URLパターン一致で広告・トラッカーを遮断",
  "permissions": ["block_rules", "inject_css"],
  "matches": ["https://*/*"],
  "entry": {
    "rules": "rules.json",
    "css": "cosmetic.css"
  }
}
```

`entry` には権限に対応するファイルを相対パスで指定します（`js` / `css` / `rules` / `commands` / `panel`）。

### 5.2 権限キー一覧

| 権限キー | できること | 主な用途 |
| --- | --- | --- |
| `inject_js` | `matches` に一致するページへ JS を自動注入 | サイト操作補助・ショートカット追加・自動整形 |
| `inject_css` | `matches` に一致するページへ CSS を自動注入 | ダークモード化・不要要素の非表示 |
| `block_rules` | `rules.json` の URL パターンに一致する遷移・通信を遮断 | 簡易広告ブロック・トラッカー遮断 |
| `commands` | `commands` の `[{ "id", "title", "script" }]` をクイックコマンドに追加 | 選択テキストの加工・コピー |
| `panel` | サイドパネルに独自 HTML を 1 枚追加 | 簡易メモ・タスク確認・開発ツール連携 |

### 5.3 検証・セキュリティ

- ZIP は 10MB 以下・展開後 20MB 以下・200 ファイル以下・1 ファイル 5MB 以下。
- パストラバーサル（`..`、絶対パス、バックスラッシュ）を拒否。
- `permissions` に未対応キー・重複・未宣言の `entry` 利用があれば拒否。
- 導入前に名前・バージョン・説明・要求権限・対象 URL パターン・追加コマンドを一覧表示し、許可ボタンを押すまで有効化しない。
- プラグインパネルは `kplug` カスタムプロトコルでプラグイン配下のファイルのみ配信し、パネル外への遷移は新しいタブで開く。
- プラグインは Tauri コマンドを呼べません（capability は UI WebView のみ）。

## 6. データ設計とリポジトリ構成

### 6.1 ローカル保存ファイル

保存先は Tauri の app data dir（Windows: `%APPDATA%\dev.fastbrowser.app`）。

| ファイル | 形式 | 保存内容 |
| --- | --- | --- |
| `config.json` | JSON | 休止タイマー秒数・検索エンジン・ショートカット設定 |
| `workspaces.json` | JSON | ワークスペース定義・タブ一覧・サイドパネル URL / 表示状態 |
| `browser.db` | SQLite | 閲覧履歴・ブックマーク・クイックコマンド検索用インデックス |
| `plugins/<id>/` | ディレクトリ | 展開済みプラグイン本体と `.state.json`（有効/無効） |

### 6.2 リポジトリ構成

```txt
/home/ryo/dev/browzer/
├── src/                      # ブラウザUI（縦タブ・URLバー・サイドパネル・コマンドパレット）
│   ├── main.ts
│   ├── components/
│   └── styles/
├── src-tauri/                # Rustコア（Tauri v2・マルチWebView・タブ休止・プラグイン管理）
│   ├── Cargo.toml
│   ├── tauri.conf.json
│   └── src/
│       ├── main.rs
│       ├── tabs.rs           # タブモデル・休止状態
│       ├── workspace.rs      # ワークスペース永続化・設定
│       ├── plugins.rs        # プラグイン展開・マニフェスト検証・注入スクリプト生成
│       └── blocker.rs        # URL ブロックルール評価
├── plugins-examples/         # 動作確認用のサンプルプラグイン（.kplug 含む）
├── docs/
│   └── DESIGN.md             # 本設計書
└── .github/
    └── workflows/
        └── build-windows.yml # Windows向け .exe / .msi 自動ビルド
```

## 7. 実装順（MVP ロードマップ）

1. **Phase 0：開発・ビルド基盤の構築** — `home-server` に Tauri v2 プロジェクトを作成し、GitHub Actions（`windows-latest`）で Windows インストーラー（`.exe` / `.msi`）が生成・ダウンロードできる構成を追加。
2. **Phase 1：最小高速ブラウザ（核）** — 縦タブ・URL バー・マルチ WebView によるタブ切替・裏タブ自動アンロード・履歴/ブックマーク保存を実装。
3. **Phase 2：Vivaldi 風パワー機能** — ワークスペース切替（裏 WS 一括休止）・サイドパネル・左右 2 画面分割・クイックコマンド（`Ctrl+K`）を実装。
4. **Phase 3：独自プラグインシステム** — プラグインファイルの D&D / URL / ファイル導入、`plugin.json` 検証、JS/CSS 注入、URL ブロック、コマンド・パネル権限、サンプルプラグイン 2 本を実装。

## 8. セキュリティ要件と実装ルール

- **プラグイン最小権限**：`permissions` と `matches` の範囲でのみ作用。プラグインからのローカルファイルシステム任意アクセスは不可。
- **インストール前確認**：プレビュー画面で名前・バージョン・要求権限・対象ドメイン/URL パターンを表示し、明示許可後に有効化。
- **UI とコンテンツの分離**：`src-tauri/capabilities/ui.json` は `webviews: ["ui"]` のみに適用。`tauri_build::AppManifest::commands` で独自コマンドを allow-list 化し、コンテンツ WebView とプラグインパネルからは Tauri コマンドを呼べない。
- **秘密情報のハードコード禁止**。
- **仕様から外れる実装変更は `docs/DESIGN.md` に理由を記録**。

## 9. 【未確定】一覧（実装上の暫定判断）

| ID | 未確定事項 | 実装上の暫定判断 |
| --- | --- | --- |
| U-1 | プロダクト名とプラグイン拡張子 | 「FastBrowser」/ `.kplug` を仮採用 |
| U-2 | UI フロントエンドの選定 | Vanilla TypeScript + Vite を採用（超軽量・依存最小） |
| U-3 | Windows インストーラーのビルド方式 | GitHub Actions `windows-latest` + Tauri CLI（NSIS / MSI）を採用 |
| U-4 | GitHub リポジトリ名と公開範囲 | `hokke414/FastBrowser` を Public リポジトリとして作成し、`/home/ryo/dev/browzer` から push |
| U-5 | 最初に作る公式プラグイン 1 本目 | サンプルとして `simple-adblock` と `page-tools` を同梱（公式採用は未確定） |

## 10. 実装上の差分・制限（仕様からの変更点）

1. **`block_rules` の通信遮断範囲**
   - トップレベル遷移とポップアップは Rust 側 `on_navigation` / `on_new_window` で確実にブロックします。
   - WebView 内のサブリソース通信は、document-start で注入した JS により `fetch` / `XMLHttpRequest` / `navigator.sendBeacon` / `WebSocket` をブロックし、CSS による広告枠非表示を行います。
   - OS 標準 WebView の API（Tauri v2 の公開 API）では画像・script タグ・Service Worker など全サブリソースのネットワーク層横取りをクロスプラットフォームに提供しないため、完全なネットワーク層フィルタは今後の WebView2 固有拡張（`WebResourceRequested`）で補完する余地があります。この理由により「通信を遮断」は現状ベストエフォートです。

2. **プラグイン注入の適用タイミング**
   - `inject_js` / `inject_css` は WebView 作成時に生成した初期化スクリプトで document-start に実行されます。SPA の `pushState` による URL 変化では `matches` を再評価しません。
   - プラグインの ON/OFF やショートカット設定変更時は、起動中のコンテンツ WebView を破棄して再作成し、新しい初期化スクリプトを適用します（ページは再読み込みされます）。

3. **スクロール位置の保持**
   - 休止時に `eval_with_callback("window.scrollY")` で取得した値をタブ状態（`workspaces.json` の `scrollY`）へ保存します。
   - 復帰時のスクロール復元は、注入スクリプトが `localStorage` に保存した位置をページ読み込み後に復元する方式も併用します（WebView 破棄をまたいで安定して復元するため）。
   - `window.scrollY` は非同期取得のため、取得前にタブが再起動された場合は世代番号で古いコールバックを無効化します。

4. **ショートカット入力の転送**
   - UI WebView では通常の `keydown` で処理します。
   - コンテンツ WebView 内では、初期化スクリプトが document-start で `keydown` を捕捉し、キャンセル可能な内部専用 URL（`https://fastbrowser-action.invalid/run/<action>`）への遷移を発生させます。Rust の `on_navigation` がこれを検知して遷移を拒否し、UI WebView に `browser://shortcut` イベントを送ります。これにより一般ページに Tauri IPC を許可せずに `Ctrl+T` 等を動作させています。
   - `browser_accelerator_keys(false)` で WebView2 側の既定ブラウザショートカットと競合しないようにしています。

5. **プラグインパネルの配信**
   - カスタムプロトコル `kplug` を登録しています。Windows では `http://kplug.localhost/<plugin-id>/<path>`、macOS/Linux では `kplug://localhost/<plugin-id>/<path>` として配信されます。
   - パネル内から外部リンクを開いた場合は、パネル内遷移を拒否して新しいタブとして開きます。

6. **プラグインコマンド実行**
   - `commands` 権限のコマンドは、アクティブタブの URL がプラグインの `matches` に一致し、ページが読み込まれている場合のみクイックコマンドに表示され、実行時にアクティブタブのコンテンツ WebView で `script` を評価します。

7. **ドラッグ＆ドロップ**
   - マルチ WebView ではドラッグ＆ドロップが WebView イベントとして届くため、UI・コンテンツ・パネルの各 WebView 作成時に Rust 側 `on_webview_event` を登録し、`.kplug` のドロップを UI WebView へ通知してステージングします。

8. **Windows インストーラー**
   - WebView2 は Windows 11 に標準搭載のため、`webviewInstallMode` は `downloadBootstrapper` とし、インストーラーサイズを抑える構成にしています。
   - 生成物は NSIS の `*-setup.exe` と WiX の `*.msi`、およびポータブルな `fastbrowser.exe` です。

9. **タブ休止タイマー**
   - 3 秒周期のバックグラウンドスレッドが、アクティブ/分割表示中のタブを除くアクティブワークスペースのタブを最終操作時刻から `sleepTimeoutSecs` 経過で休止します。非アクティブワークスペースのタブは切替時に即時休止します。
   - `sleepTimeoutSecs = 0` で自動休止を無効化します。

10. **Tauri Updater（自動更新）**
    - `tauri-plugin-updater` と `tauri-plugin-process` を導入し、capability `ui` に `updater:default` / `process:allow-restart` を付与しています（UI WebView のみ）。
    - `bundle.createUpdaterArtifacts = true`、`plugins.updater.pubkey` に生成した公開鍵、`endpoints` に `https://github.com/hokke414/FastBrowser/releases/latest/download/latest.json`、Windows の `installMode` は `passive` を設定しています。
    - 署名用の秘密鍵はリポジトリ外（`~/.config/fastbrowser/updater.key`）に保存し、GitHub Actions の Secrets `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` に登録しています。
    - リポジトリは Public で運用します。`v*` タグのビルドで NSIS インストーラーの `.sig` から `latest.json` を生成し、Release を自動公開（latest に設定）します。これにより `https://github.com/hokke414/FastBrowser/releases/latest/download/latest.json` から未認証で更新情報を取得できます。
    - 更新を配信する際はバージョンを上げて新しい `vX.Y.Z` タグを push します。署名鍵ペアは変更せず GitHub Secrets に維持する必要があります。

11. **動画再生時のメモリ節約**
    - 動画・音声が再生中のタブが裏に回った場合、`eval_with_callback` で注入スクリプトを実行して再生中のメディア要素を検出・一時停止し、再生位置を `localStorage` に保存したうえでそのタブを即時休止（WebView 破棄）します。設定 `sleepMediaTabs`（既定 `true`）で無効化できます。無効時は従来どおりバックグラウンド再生を維持します。
    - 復帰時は注入スクリプトが `loadedmetadata` で保存済みの再生位置へシーク復元します（自動再生はブラウザの自動再生ポリシーに従い行いません）。
    - バックグラウンドで起動中のまま残っているコンテンツ WebView には、Windows の WebView2 API（`ICoreWebView2_19::SetMemoryUsageTargetLevel`）で `Low` メモリ使用量ターゲットを設定し、前面復帰時に `Normal` へ戻します（Windows 以外では no-op）。バックグラウンドタブは従来どおり休止タイマーでも破棄されます。
    - 制限: 前面で再生中の動画デコード自体のメモリは OS / WebView2 の GPU・メディアプロセス側で消費されるため、アプリから直接解放することはできません。本対策は複数タブ・裏タブ・休止復帰時の蓄積メモリと裏でのデコード継続を抑えるものです。

12. **履歴・ブックマーク・検索インデックス**
    - `browser.db` に `history` / `bookmarks` / `command_index` テーブルを作成し、ページ読み込み完了時に履歴を記録、タイトル変更時に最新履歴とインデックスを更新します。
    - クイックコマンドは `command_index` の LIKE 検索でブックマーク・履歴・プラグインコマンドを取得し、タブ・操作コマンドは UI 側の現在状態から合成します。
