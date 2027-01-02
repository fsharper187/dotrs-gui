# dotrs-gui

## 概要

`dotrs-gui` は、`dotrs` v1.4.0 / `dotrs-gpu` v1.0.0 / `dotrs-font` v1.0.0 上に構築された、`#![no_std]` + `alloc`・外部 `crates.io` 依存ゼロ・全 5 ターゲット対応の軽量ネイティブ GUI 基盤です。

- **対応ターゲット**: Windows MSVC (`x86_64-pc-windows-msvc`) / Linux glibc (`x86_64-unknown-linux-gnu`) / Linux musl (`x86_64-unknown-linux-musl`) / UEFI GOP (`x86_64-unknown-uefi`) / Bare-Metal (`x86_64-unknown-none`)
- **DisplayList v1**: 48 バイト自己検証封筒（`DGUIDL` ヘッダ・`XxHash64`・32 バイト均一コマンドスロット・全 8 オペコード・16 バイト文字単位色付きグリフ・Quota 検証・Zstd 対応）
- **FPU ゼロ `CpuBackend`**: 64x64 Dirty Tile 追跡・オクルージョンカリング・`Tier0Font` / `DfntFont` 描画・Write-Only フラッシュ
- **`v0.2.0` GPU 統合と縮退**: `dotrs-gpu` 統合 `GpuBackend` Early-Z 2 パス描画、`SpirvBuilder` 内蔵シェーダ群、48 バイト `PipelineCache`、`GpuGlyphAtlas`、および GPU 未対応環境での `CpuBackend` 透過的自動縮退
- **`v1.1.0` 機能拡張**: 2 層ウィンドウ設計（既定 `Frameless` 土台 `WindowOptions` ＋ 上位枠 `WindowFrame`［`OsDefault` / `Minimal` / `DotrsSlim` / `Windows`］、`TitleBar`、`CaptionButtons`、動的 `resizable`、余白ドラッグ移動、`Alt + Enter` 全画面、`on_close_requested`）、単一 `GuiRenderer` 共有マルチ `MainWindow`（`MultiWindowSession`）と 0 コピー横断タブ D&D（`TabTearOffEvent` / `TabExternalDropEvent`）、4 辺個別 `Insets` / `Padding` / `Margin` と自動伸長 `DockStyle`、`Tab` 階層制御 / `Esc` 非干渉 / ATOK 共存インライン IME 下線描画、可変 `FileDropQuota` 付き OS ファイル D&D、`EventDriven` 自動起床 `FrameCaptureHub`、`CapturedFrame::try_crop_rect`、および `#[cfg(feature = "gpu")]` 非ブロッキング `GpuFrameTap` / `GpuFrameExportRing`
- **`dotrs-gui-pal` 完全隔離アーキテクチャ**: ワークスペース内で `unsafe` と OS `#[cfg]` を `crates/dotrs-gui-pal` に完全隔離。Windows では `kernel32.dll` のみの静的インポートから `user32.dll` / `gdi32.dll` / 任意の `shell32.dll` / `imm32.dll` を動的ロード（`LOAD_LIBRARY_SEARCH_SYSTEM32`）し、Linux では `libc` のみの静的リンクから `libwayland-client.so.0` / `libxcb.so.1` を実行時動的ロード（`Auto` 時は `Wayland -> XCB -> Headless` の順で自動選択）

## ビルドと検証コマンド

```sh
cargo setup-gui
cargo test-uefi
cargo test-none
cargo test-all
```

## ライセンス（デュアルライセンス：`MITNC-1.0 OR Commercial`）

本リポジトリは、`MITNC-1.0` または商用ライセンスのデュアルライセンスで提供されます。**標準の MIT ライセンスではありません。**

利用条件の詳細は、ルートディレクトリの以下の 3 ファイルを参照してください。

- `LICENSE`
- `LICENSE-MITNC`
- `LICENSE-COMMERCIAL`

商用ライセンス等のお問い合わせは、以下の公開 URL をご利用ください。

- リポジトリ: https://github.com/fsharper187/dotrs-gui
- アカウント: https://github.com/fsharper187

## 外部コントリビューション（Pull Request 不受理方針）

単独著作権保持およびサプライチェーン安全性維持のため、外部からの Pull Request（コードおよび文書）は一切受け付けていません。

## 商標および非提携に関する免責事項

本プロジェクトは独立した個人の研究開発プロジェクトであり、以下の 4 社・団体およびその製品・サービスとは一切無関係（非提携・非公認・非推奨）です。

- Microsoft Corporation（.NET, C#, Windows 等）
- Google LLC（Gemini 等）
- The Khronos Group Inc.（Vulkan, SPIR-V 等）
- Anthropic, PBC（Claude 等）
