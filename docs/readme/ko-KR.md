<p align="center">
  <a href="https://player.playones.com/"><picture><source media="(prefers-reduced-motion: reduce)" srcset="../../docs/assets/readme/openplayer-cinema.webp"><img src="../../docs/assets/readme/openplayer-cinema.gif" alt="OpenPlayer 홈페이지 · 해 질 녘의 유리 도시" width="100%"></picture></a>
</p>

<p align="center">
  <strong>OpenPlayer는 Windows, Mac, Linux에서 사용하는 AI 네이티브 고성능 오픈 소스 미디어 플레이어입니다. 보안과 확장성을 중요하게 생각합니다.</strong>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/v/release/AreChen/OpenPlayer?sort=semver&amp;display_name=tag&amp;label=release&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=github&amp;logoColor=white" alt="Release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/downloads/AreChen/OpenPlayer/total?label=downloads&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Downloads"></a>
  <a href="#stars"><img src="https://img.shields.io/github/stars/AreChen/OpenPlayer?label=stars&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Stars"></a>
  <a href="https://github.com/AreChen/OpenPlayer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AreChen/OpenPlayer/ci.yml?branch=main&amp;label=CI&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=githubactions&amp;logoColor=white" alt="CI"></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-7753B7?style=flat-square&amp;labelColor=302B3D" alt="GPLv3"></a>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/%EB%8B%A4%EC%9A%B4%EB%A1%9C%EB%93%9C-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="다운로드"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
  <a href="https://player.playones.com/"><img src="https://img.shields.io/badge/%ED%99%88%ED%8E%98%EC%9D%B4%EC%A7%80-292436?style=for-the-badge&amp;logo=homepage&amp;logoColor=white" alt="홈페이지"></a>
  <a href="https://github.com/AreChen/openplayer-plugins"><img src="https://img.shields.io/badge/%ED%94%8C%EB%9F%AC%EA%B7%B8%EC%9D%B8-292436?style=for-the-badge&amp;logo=webassembly&amp;logoColor=white" alt="플러그인"></a>
  <a href="../../docs/architecture/README.md"><img src="https://img.shields.io/badge/%EB%AC%B8%EC%84%9C-292436?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="문서"></a>
  <a href="https://github.com/AreChen/OpenPlayer/issues"><img src="https://img.shields.io/badge/%EB%AC%B8%EC%A0%9C_%EC%8B%A0%EA%B3%A0-292436?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="문제 신고"></a>
</p>

<p align="center">
  <a href="../../README.md"><img src="https://img.shields.io/badge/English-494458?style=flat" alt="English" height="24"></a>
  <a href="../../README.zh-CN.md"><img src="https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-494458?style=flat" alt="简体中文" height="24"></a>
  <a href="../../docs/readme/zh-Hant.md"><img src="https://img.shields.io/badge/%E7%B9%81%E9%AB%94%E4%B8%AD%E6%96%87-494458?style=flat" alt="繁體中文" height="24"></a>
  <a href="../../docs/readme/ja-JP.md"><img src="https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-494458?style=flat" alt="日本語" height="24"></a>
  <img src="https://img.shields.io/badge/%E2%9C%93_%ED%95%9C%EA%B5%AD%EC%96%B4-7753C5?style=flat" alt="✓ 한국어" height="24">
  <a href="../../docs/readme/es-ES.md"><img src="https://img.shields.io/badge/Espa%C3%B1ol-494458?style=flat" alt="Español" height="24"></a>
  <a href="../../docs/readme/pt-BR.md"><img src="https://img.shields.io/badge/Portugu%C3%AAs_%28Brasil%29-494458?style=flat" alt="Português (Brasil)" height="24"></a>
  <a href="../../docs/readme/fr-FR.md"><img src="https://img.shields.io/badge/Fran%C3%A7ais-494458?style=flat" alt="Français" height="24"></a>
  <a href="../../docs/readme/de-DE.md"><img src="https://img.shields.io/badge/Deutsch-494458?style=flat" alt="Deutsch" height="24"></a>
</p>

## OpenPlayer를 만드는 이유

미디어 플레이어는 어떻게 만들까 궁금했어요. 하나씩 배우고 실험하다 보니 우리가 매일 쓰고 싶은 플레이어를 직접 만들어 보고 싶어졌습니다.

**기다리는 시간을 줄이고 싶었어요.** 대사를 놓쳐서 5초를 되감았다면 바로 다시 듣고 싶잖아요. 그래서 영상이 빨리 열리고, 원하는 장면으로 바로 이동하고, 끊김 없이 재생되도록 꾸준히 개선하고 있어요.

**다른 파일도 지키고 싶었어요.** 미리 보기 이미지 한 장을 만들 때도 영상을 읽어야 해요. 4.0부터는 기본적으로 권한이 제한된 별도 프로세스에서 로컬 파일을 재생하고 미리 봅니다. 문제가 생겼을 때 피해를 줄여 주지만 파일 자체의 안전을 보장하지는 않아요.

**내게 딱 맞게 쓰세요.** 기본 기능만 쓰거나 플러그인을 더해 보세요. AI와 함께 직접 만들 수도 있어요. 우리도 아직 배우고 있습니다. [아이디어를 나누거나](https://github.com/AreChen/OpenPlayer/issues) [개발에 참여해 주세요](../../CONTRIBUTING.md).

## OpenPlayer 둘러보기

[![오른쪽에 재생 목록이 열린 채로 Light Years를 재생 중인 OpenPlayer](../../docs/assets/readme/openplayer-film.webp)](../../docs/assets/readme/openplayer-film.mp4)

[▶ OpenPlayer 소개 영상 보기 · 38초](../../docs/assets/readme/openplayer-film.mp4)

<details>
<summary>폴더와 동영상 미리 보기 펼치기</summary>

![폴더와 동영상 미리 보기 펼치기](../../docs/assets/readme/media-browser.webp)

</details>

## 플러그인 생태계

**설정 → 플러그인 → 둘러보기**에서 플러그인을 선택하고 권한을 확인하세요. 운영체제와 프로세서 아키텍처에 맞는 플러그인이 표시되며 새로 설치하면 기본적으로 활성화됩니다.

**미디어 라이브러리** 플러그인으로 Jellyfin에 연결하고 **AI 자막** 플러그인으로 기기에서 음성을 인식하세요. **동영상 내보내기** 플러그인과 FFmpeg를 함께 사용하면 클립을 GIF로 저장할 수 있습니다.

[공식 플러그인](https://github.com/AreChen/openplayer-plugins) · [Rust SDK 3](../../docs/plugins/native-sdk.md) · [Plugin CLI](../../tools/plugin-cli/README.md)

## AI 도우미

AI 접근은 기본적으로 꺼져 있습니다. **설정 → AI 접근**에서 켠 다음 Codex, Claude Code, OpenCode 또는 Pi를 선택하세요. Pi에는 호환되는 MCP 어댑터가 필요합니다.

> 강의 폴더에 있는 동영상을 수업 순서대로 재생 목록에 넣어 줘.

> 이번 회차의 자막을 읽고 타임스탬프와 함께 요약해 줘.

> 내 IPTV 목록에서 뉴스 채널 네 개를 찾아 2 × 2로 동시에 재생해 줘.

연결된 도우미는 로컬 미디어와 재생 기록에 접근할 수 있습니다. 클라이언트에서 콘텐츠를 클라우드 모델로 보낼 수 있습니다. [MCP & Agent Skills](../../docs/architecture/control-3.md)

## 개발과 기여

지정된 Rust 도구 모음과 운영체제에 맞는 libmpv 개발 파일을 설치하고 저장소 최상위 디렉터리에서 다음 명령을 실행하세요.

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
```

[빌드 가이드](../../docs/architecture/README.md#build) · [로드맵](../../docs/architecture/roadmap.md) · [기여 안내](../../CONTRIBUTING.md) · [Issues](https://github.com/AreChen/OpenPlayer/issues)

## 기여자

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer&amp;columns=12" alt="기여자"></a>

[모든 기여자](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [번역 참여](../../CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

<a name="stars"></a>

## 스타 수 추이

<a href="https://www.star-history.com/?repos=AreChen%2FOpenPlayer&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left&amp;theme=dark">
    <img src="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left" width="720" alt="스타 수 추이 · AreChen/OpenPlayer">
  </picture>
</a>

## 라이선스

[GPLv3](../../LICENSE)
