# FastBrowser v0.1

超軽量カスタムブラウザ（仮称: FastBrowser）。Chromium を同梱せず、Tauri v2 + OS 標準 WebView（Windows は WebView2）で動く Vivaldi 風ブラウザです。

- 縦タブ・URL バー・タブ切替・履歴・ブックマーク
- 裏タブ自動アンロード（既定 5 分、設定変更可）
- ワークスペース切替（非アクティブ WS は一括休止）
- サイドパネル（Web パネル / プラグインパネル）
- 2 画面分割（左右タイリング）
- クイックコマンド（`Ctrl+K`）
- 独自プラグイン（`.kplug` = ZIP）のドラッグ＆ドロップ / URL / ファイル導入、ON/OFF、権限確認
- キーボードショートカット（`Ctrl+T` / `Ctrl+W` / `Ctrl+L` / `Ctrl+K` / `Ctrl+B` / `Ctrl+Shift+D` / `Ctrl+R`）
- Tauri Updater による署名付きアップデート（設定画面の「アップデートを確認」から実行）

要件定義書: `docs/DESIGN.md`（Notion 設計書 v0.1 の内容と実装上の差分・制限を記録）

## 開発環境

- Node.js 22 以上（開発時は Vite 6）
- Rust stable（1.77 以上）
- Windows 向けビルドは GitHub Actions（`windows-latest`）を想定
- Linux（home-server）ではフロントエンドのビルドとコアの Rust テストを実行可能

```bash
npm install
npm run build          # tsc --noEmit && vite build
```

### Rust コアのテスト（Tauri 非依存部分）

```bash
cargo test --manifest-path src-tauri/Cargo.toml --no-default-features
```

### アプリの確認

```bash
# デスクトップ環境がある場合
npm run dev:tauri
```

Linux の home-server には GUI / WebKitGTK 開発パッケージがないため、`cargo check` で Tauri 統合コードまで型検査する場合は WebKitGTK 系の pkg-config 情報が必要です。Windows 実機向けの成果物は GitHub Actions の `Build Windows app` ワークフローで生成します。

## Windows インストーラーの生成

`.github/workflows/build-windows.yml` を `workflow_dispatch` で手動実行するか、`v*` タグを push すると `windows-latest` 上で以下が生成されます。

- NSIS インストーラー: `src-tauri/target/release/bundle/nsis/*-setup.exe`
- MSI インストーラー: `src-tauri/target/release/bundle/msi/*.msi`
- ポータブル実行ファイル: `src-tauri/target/release/fastbrowser.exe`

実行後の Artifact または Release からダウンロードできます。

### アップデーター（Tauri Updater）

- `tauri-plugin-updater` / `tauri-plugin-process` を導入し、`bundle.createUpdaterArtifacts = true` で署名付き更新アーティファクトを生成します。
- 設定画面の「アップデート」→「アップデートを確認」から最新リリースを確認し、ダウンロード・インストール・再起動を行えます。
- 署名鍵はリポジトリ外の `~/.config/fastbrowser/updater.key`（パスワードは `updater.key.password`）に保存しています（秘密鍵は絶対にコミットしないでください）。公開鍵は `src-tauri/tauri.conf.json` の `plugins.updater.pubkey` に設定済みです。
- GitHub Actions では以下の Secrets を使用します（設定済み）。
  - `TAURI_SIGNING_PRIVATE_KEY`
  - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`
- `v*` タグを push すると Windows ビルドが走り、`latest.json` と `.sig` を含むドラフト Release が作成されます。アプリの更新先は `https://github.com/hokke414/FastBrowser/releases/latest/download/latest.json` です。
- **注意（プライベートリポジトリ）**: GitHub Releases のアセットはプライベートリポジトリでは未認証ダウンロードできないため、アプリ内のアップデート確認は現状そのままでは認証エラーになります。実運用では (1) リポジトリを公開する、(2) 更新用の公開エンドポイント（署名済み `latest.json` とインストーラーを配信）を用意して `endpoints` を変更する、(3) 認証ヘッダーを安全に注入する専用更新サーバーを使う、のいずれかが必要です。なお Release はドラフトで作られるため、更新配信前に手動で公開する必要もあります。

## データ保存先

Tauri のアプリデータディレクトリ（Windows では `%APPDATA%\dev.fastbrowser.app`）に保存されます。

| ファイル | 内容 |
| --- | --- |
| `config.json` | 休止タイマー秒数・検索エンジン・ショートカット |
| `workspaces.json` | ワークスペース定義・タブ一覧・サイドパネル URL / 表示状態 |
| `browser.db` | 履歴・ブックマーク・クイックコマンド検索用インデックス（SQLite） |
| `plugins/<id>/` | 展開済みプラグイン本体と `.state.json`（有効/無効） |

## 独自プラグイン `.kplug`

ZIP アーカイブのルートに `plugin.json` を置き、拡張子を `.kplug` にした単一ファイルです。ウィンドウへのドラッグ＆ドロップ、プラグイン管理画面からの URL 指定、ファイル選択で導入できます。導入前に名前・バージョン・要求権限・対象 URL パターンを確認し、明示的に許可した場合のみ有効化されます。

### `plugin.json` の例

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

### 権限キーと `entry`

| 権限キー | `entry` のファイル | 内容 |
| --- | --- | --- |
| `inject_js` | `js` | `matches` に一致するページへ JavaScript を document-start で注入 |
| `inject_css` | `css` | `matches` に一致するページへ CSS を注入 |
| `block_rules` | `rules` | `rules.json` の URL パターンに一致する遷移・通信をブロック |
| `commands` | `commands` | クイックコマンドにコマンドを追加（`[{ "id", "title", "script" }]`） |
| `panel` | `panel` | サイドパネルに HTML ツールを 1 枚追加 |

- `matches` は `https://*/*` のような glob（`*` / `?`）で指定します。
- `rules.json` は文字列配列、または `{ "rules": ["..."] }` 形式です。`*` / `?` の glob のほか、`||example.com^` 形式のドメイン指定に対応します。
- `inject_js` / `inject_css` / `commands` を使う場合は `matches` が必須です。
- ZIP は 10MB 以下、展開後 20MB 以下、200 ファイル以下。パストラバーサルや未宣言の権限による `entry` は拒否されます。

サンプルは `plugins-examples/` にあります。

- `simple-adblock.kplug` — `block_rules` + `inject_css`
- `page-tools.kplug` — `inject_js` + `commands` + `panel`

`plugins-examples/build.py` でサンプルの `.kplug` を再生成できます。

## セキュリティ

- Tauri の capability は UI WebView（ラベル `ui`）のみに付与しています。一般 Web ページのコンテンツ WebView とプラグインパネルには Tauri コマンドの権限がありません。
- 独自コマンドは `tauri_build::AppManifest` で allow-list 化し、UI WebView の capability に明示列挙しています。
- プラグインパネルはカスタムプロトコル `kplug` でプラグイン配下のファイルのみ配信し、パストラバーサルを拒否します。

## ディレクトリ構成

```txt
├── src/                         # UI（Vanilla TypeScript + Vite）
│   ├── main.ts
│   ├── api.ts / types.ts / util.ts
│   ├── components/              # sidebar / content / modals / icons
│   └── styles/main.css
├── src-tauri/                   # Rust コア（Tauri v2 + multiwebview）
│   ├── Cargo.toml
│   ├── tauri.conf.json
│   ├── capabilities/ui.json
│   └── src/
│       ├── tabs.rs              # タブモデル
│       ├── workspace.rs         # ワークスペース・設定の永続化
│       ├── plugins.rs           # .kplug 検証・展開・注入スクリプト生成
│       ├── blocker.rs           # URL パターンマッチ・ブロック判定
│       ├── db.rs                # SQLite（履歴・ブックマーク・検索インデックス）
│       ├── urlutil.rs           # URL 正規化・検索 URL 生成
│       └── app/                 # Tauri 統合（state / commands / protocol）
├── plugins-examples/            # サンプルプラグインと .kplug
├── docs/DESIGN.md               # 設計書・実装差分
└── .github/workflows/           # Windows ビルド・CI
```
