<p align="center">
  <a href="https://player.playones.com/"><img src="../../docs/assets/readme/openplayer-cinema.webp" alt="OpenPlayer 官網 · 暮色中的《玻璃之城》" width="100%"></a>
</p>

<p align="center">
  <strong>OpenPlayer 是一款支援 Windows、macOS 和 Linux 的開放原始碼影音播放器。</strong>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/v/release/AreChen/OpenPlayer?sort=semver&amp;display_name=tag&amp;label=release&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=github&amp;logoColor=white" alt="Release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/downloads/AreChen/OpenPlayer/total?label=downloads&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Downloads"></a>
  <a href="#stars"><img src="https://img.shields.io/github/stars/AreChen/OpenPlayer?label=stars&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Stars"></a>
  <a href="https://github.com/AreChen/OpenPlayer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AreChen/OpenPlayer/ci.yml?branch=main&amp;label=CI&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=githubactions&amp;logoColor=white" alt="CI"></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-7753B7?style=flat-square&amp;labelColor=302B3D" alt="GPLv3"></a>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/%E4%B8%8B%E8%BC%89-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="下載"></a>
  <a href="https://player.playones.com/"><img src="https://img.shields.io/badge/%E5%AE%98%E7%B6%B2-292436?style=for-the-badge&amp;logo=homepage&amp;logoColor=white" alt="官網"></a>
  <a href="https://github.com/AreChen/openplayer-plugins"><img src="https://img.shields.io/badge/%E5%A4%96%E6%8E%9B-292436?style=for-the-badge&amp;logo=webassembly&amp;logoColor=white" alt="外掛"></a>
  <a href="../../docs/architecture/README.md"><img src="https://img.shields.io/badge/%E8%AA%AA%E6%98%8E%E6%96%87%E4%BB%B6-292436?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="說明文件"></a>
  <a href="https://github.com/AreChen/OpenPlayer/issues"><img src="https://img.shields.io/badge/%E5%9B%9E%E5%A0%B1%E5%95%8F%E9%A1%8C-292436?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="回報問題"></a>
</p>

<p align="center">
  <a href="../../README.md"><img src="https://img.shields.io/badge/English-494458?style=flat" alt="English" height="24"></a>
  <a href="../../README.zh-CN.md"><img src="https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-494458?style=flat" alt="简体中文" height="24"></a>
  <img src="https://img.shields.io/badge/%E2%9C%93_%E7%B9%81%E9%AB%94%E4%B8%AD%E6%96%87-7753C5?style=flat" alt="✓ 繁體中文" height="24">
  <a href="../../docs/readme/ja-JP.md"><img src="https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-494458?style=flat" alt="日本語" height="24"></a>
  <a href="../../docs/readme/ko-KR.md"><img src="https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-494458?style=flat" alt="한국어" height="24"></a>
  <a href="../../docs/readme/es-ES.md"><img src="https://img.shields.io/badge/Espa%C3%B1ol-494458?style=flat" alt="Español" height="24"></a>
  <a href="../../docs/readme/pt-BR.md"><img src="https://img.shields.io/badge/Portugu%C3%AAs_%28Brasil%29-494458?style=flat" alt="Português (Brasil)" height="24"></a>
  <a href="../../docs/readme/fr-FR.md"><img src="https://img.shields.io/badge/Fran%C3%A7ais-494458?style=flat" alt="Français" height="24"></a>
  <a href="../../docs/readme/de-DE.md"><img src="https://img.shields.io/badge/Deutsch-494458?style=flat" alt="Deutsch" height="24"></a>
</p>

## 主要功能

| 功能 | 使用情境 |
| --- | --- |
| **原生播放** | 以 Rust 與 GPUI Fast 打造原生介面，透過 libmpv 播放 MP4、MKV、WebM 等格式。可載入外掛字幕、在進度列預覽畫面，或逐格查看細節。 |
| **沙盒播放** | 從 4.0 起，Windows、macOS 和 Linux 預設在權限受限的處理程序中預覽及播放本機媒體。 |
| **畫質增強** | Windows 支援 HDR 輸出。在相容的硬體上，可使用 LSFG4 或 XeFG 補幀，並透過 DLSS NR 提升畫質。 |
| **媒體管理** | 安裝媒體庫外掛後，瀏覽本機資料夾、Jellyfin、OpenList 和 WebDAV，從上次中斷處繼續觀看。 |
| **擴充功能** | 選裝 IPTV、錄影與片段匯出等外掛，也能用 Rust 和 WebAssembly 開發自己的工具。 |
| **AI 控制** | 透過 MCP 連接助理，搜尋字幕、整理播放清單，或分別控制多個播放視窗。 |
| **多路播放** | 同時觀看最多 16 路影片和直播。按一下切換音訊來源，按兩下放大或還原。 |

## 介面預覽

![OpenPlayer 播放《雲端之上》，右側展開播放清單，底部顯示進度列](../../docs/assets/readme/openplayer-playlist.webp)

<details>
<summary>展開查看檔案瀏覽器與影片預覽</summary>

![展開查看檔案瀏覽器與影片預覽](../../docs/assets/readme/media-browser.webp)

</details>

## 為什麼連縮圖也要隔離？

開啟資料夾時，解碼器可能已在讀取影片以產生縮圖。OpenPlayer 將媒體的唯讀存取權交給受限的處理程序，減少解碼器出錯時能存取的資源，也不必等整個檔案掃描完才播放。沙盒無法保證檔案安全，網路串流和外掛程式本身也不在保護範圍內。

Windows 透過 D3D11 共用紋理。Mac 和 Linux 將繪圖與播放控制分開，避免耗時的播放指令延誤下一幀。在同一台 Linux 電腦上播放同一段 1080p30 影片時，OpenPlayer 4.0.0 的 CPU 使用率比 3.10.5 低約 49%。實際效果視硬體與驅動程式而定。

[隔離範圍、效能實測與升級說明](../releases/v4.0.0.md)

## 下載

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/%E4%B8%8B%E8%BC%89%E6%9C%80%E6%96%B0%E7%89%88-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="下載最新版"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
</p>

在發行頁面的 **Assets** 中，依檔名結尾選擇安裝套件。

- **Windows x64** · `x64-setup.exe`
- **macOS** · Apple Silicon `arm64.dmg`
- **Linux x64** · `amd64.deb` · `amd64.AppImage`

從 3.x 升級請下載完整安裝套件。Linux 需要 bubblewrap 0.8 以上版本，AppImage 也需要。

macOS 安裝套件採用臨時簽署，尚未通過 Apple 公證。

在 **設定 → 關於** 檢查更新。Windows 會在本機 libmpv 校驗值相符時自動選擇「輕量更新」。macOS 和 Linux 會下載完整套件。

目前可從 GitHub 下載並直接安裝 OpenPlayer。Microsoft Store（Windows）和 Flathub（Linux 的 Flatpak 版）仍在規劃中，尚未上架。上架後，透過這些管道安裝的版本將由商店或軟體中心管理更新。

## 外掛生態系

開啟 **設定 → 外掛 → 發現**，選擇外掛並確認所需權限。新安裝的外掛預設啟用，清單會依照作業系統與處理器架構篩選。

用 **媒體庫** 連接 Jellyfin，用 **AI 即時字幕** 在本機辨識語音，或用 **影片匯出** 搭配 FFmpeg 將精采片段製成 GIF。

[官方外掛](https://github.com/AreChen/openplayer-plugins) · [Rust SDK 3](../../docs/plugins/native-sdk.md) · [Plugin CLI](../../tools/plugin-cli/README.md)

## AI 助理

AI 存取功能預設關閉。在 **設定 → AI 接入** 啟用後，可選擇 Codex、Claude Code、OpenCode 或 Pi。Pi 需要相容的 MCP 轉接器。

> 把課程資料夾中的影片依上課順序整理成播放清單。

> 閱讀這一集的字幕，提供一份附時間戳記的摘要。

> 從我的 IPTV 清單挑出四個新聞頻道，以四分割畫面同時播放。

已連接的助理可存取本機媒體與歷史紀錄，用戶端可能將內容傳送至雲端模型。 [MCP & Agent Skills](../../docs/architecture/control-3.zh-CN.md)

## 開發與貢獻

安裝專案指定的 Rust 工具鏈和對應平台的 libmpv 開發檔案後，在儲存庫根目錄執行以下指令。

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
```

[建置指南](../../docs/architecture/README.md#build) · [開發藍圖](../../docs/architecture/roadmap.zh-CN.md) · [參與貢獻](../../CONTRIBUTING.md) · [Issues](https://github.com/AreChen/OpenPlayer/issues)

## 貢獻者

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer&amp;columns=12" alt="貢獻者"></a>

[所有貢獻者](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [協助翻譯](../../CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

<a name="stars"></a>

## 星號成長曲線

<a href="https://www.star-history.com/?repos=AreChen%2FOpenPlayer&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left&amp;theme=dark">
    <img src="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left" width="720" alt="星號成長曲線 · AreChen/OpenPlayer">
  </picture>
</a>

## 授權條款

[GPLv3](../../LICENSE)
