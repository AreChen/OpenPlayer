<p align="center">
  <a href="https://player.playones.com/"><picture><source media="(prefers-reduced-motion: reduce)" srcset="../../docs/assets/readme/openplayer-cinema.webp"><img src="../../docs/assets/readme/openplayer-cinema.gif" alt="OpenPlayer 官網 · 暮色中的《玻璃之城》" width="100%"></picture></a>
</p>

<p align="center">
  <strong>OpenPlayer 是一款高效能、AI 原生的開放原始碼影音播放器，重視安全與擴充性，支援 Windows、Mac 和 Linux。</strong>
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
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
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

## 為什麼做 OpenPlayer？

一開始，我們只是想弄懂影音播放器是怎麼運作的。一邊學、一邊試，漸漸就想做出一款自己每天都想用的播放器。

**少等一下。** 沒聽清楚一句台詞，往回拉五秒，就想馬上聽到。我們一直在想辦法讓影片開得更快、快轉更順手、播放更流暢。

**多一層保護。** 就連顯示縮圖也得先讀取影片。從 4.0 起，本機播放和預覽預設由權限受限的獨立程序處理。即使讀取影片時出了問題，也能盡量保護電腦裡的其他檔案。這無法保證影片本身安全。

**用起來合你心意。** 喜歡簡單，裝好就能用。想加點什麼，可以安裝外掛，也可以請 AI 幫你做一個。我們還在摸索，歡迎[分享想法](https://github.com/AreChen/OpenPlayer/issues)，也歡迎[一起動手](../../CONTRIBUTING.md)。

## 看看 OpenPlayer

[![OpenPlayer 正在播放《光年》，右側展開播放清單](../../docs/assets/readme/openplayer-film.webp)](../../docs/assets/readme/openplayer-film.mp4)

[▶ 觀看 OpenPlayer 介紹短片 · 38 秒](../../docs/assets/readme/openplayer-film.mp4)

<details>
<summary>展開查看檔案瀏覽器與影片預覽</summary>

![展開查看檔案瀏覽器與影片預覽](../../docs/assets/readme/media-browser.webp)

</details>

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
