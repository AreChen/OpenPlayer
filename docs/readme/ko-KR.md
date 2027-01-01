<p align="center">
  <a href="https://player.playones.com/"><img src="../../docs/assets/readme/openplayer-cinema.webp" alt="OpenPlayer 홈페이지 · 해 질 녘의 유리 도시" width="100%"></a>
</p>

<p align="center">
  <strong>OpenPlayer는 Windows, macOS, Linux용 오픈 소스 동영상 및 오디오 플레이어입니다.</strong>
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

## 주요 기능

| 기능 | 활용 방법 |
| --- | --- |
| **네이티브 재생** | Rust와 GPUI Fast로 만든 네이티브 인터페이스에서 libmpv로 MP4, MKV, WebM 파일을 재생합니다. 외부 자막을 불러오고 탐색 막대에서 장면을 미리 보거나 한 프레임씩 이동할 수 있습니다. |
| **샌드박스 재생** | 4.0부터 Windows, macOS, Linux에서 로컬 미디어 미리보기와 재생을 기본적으로 권한이 제한된 프로세스에서 실행합니다. |
| **화질 개선** | Windows에서 HDR을 출력할 수 있습니다. 호환 기기에서는 LSFG4 또는 XeFG로 프레임을 생성하고 DLSS NR로 화질을 개선할 수 있습니다. |
| **미디어 라이브러리** | 라이브러리 플러그인을 설치하면 로컬 폴더, Jellyfin, OpenList, WebDAV를 탐색하고 지난번에 멈춘 지점부터 이어 볼 수 있습니다. |
| **기능 확장** | IPTV, 녹화, 클립 내보내기 등 필요한 플러그인을 설치하거나 Rust와 WebAssembly로 직접 도구를 만드세요. |
| **AI 제어** | MCP로 도우미를 연결해 자막을 검색하고 재생 목록을 정리하거나 각 플레이어 창을 따로 제어하세요. |
| **멀티뷰** | 동영상과 생방송을 최대 16개까지 함께 시청하세요. 클릭하면 소리가 전환되고 더블 클릭하면 화면이 확대되거나 원래대로 돌아옵니다. |

## 화면 미리 보기

![OpenPlayer에서 Above the Clouds를 재생하는 모습과 오른쪽 재생 목록, 하단 탐색 막대](../../docs/assets/readme/openplayer-playlist.webp)

<details>
<summary>폴더와 동영상 미리 보기 펼치기</summary>

![폴더와 동영상 미리 보기 펼치기](../../docs/assets/readme/media-browser.webp)

</details>

## 썸네일도 격리하는 이유

폴더만 열어도 디코더가 썸네일을 만들기 위해 영상을 읽을 수 있습니다. OpenPlayer는 해당 파일의 읽기 권한만 제한된 프로세스에 전달해 디코더 오류의 영향을 줄입니다. 전체 파일 검사를 기다리지 않고 재생할 수 있습니다. 샌드박스는 파일의 안전을 보장하지 않으며 네트워크 재생과 플러그인 자체는 보호 범위에서 제외됩니다.

Windows에서는 D3D11 텍스처를 공유합니다. Mac과 Linux에서는 재생 명령 처리가 늦어져도 다음 프레임을 그릴 수 있도록 렌더링과 재생 제어를 분리했습니다. 같은 Linux 컴퓨터에서 동일한 1080p30 영상을 재생했을 때 OpenPlayer 4.0.0의 CPU 사용률은 3.10.5보다 약 49% 낮았습니다. 하드웨어와 드라이버에 따라 결과가 달라집니다.

[보호 범위, 성능 측정 및 업그레이드 안내](../releases/v4.0.0.md)

## 다운로드

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/%EC%B5%9C%EC%8B%A0_%EB%B2%84%EC%A0%84_%EB%8B%A4%EC%9A%B4%EB%A1%9C%EB%93%9C-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="최신 버전 다운로드"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
</p>

릴리스 페이지의 **Assets** 목록에서 파일 이름의 끝부분을 확인하고 설치 파일을 선택하세요.

- **Windows x64** · `x64-setup.exe`
- **macOS** · Apple Silicon `arm64.dmg`
- **Linux x64** · `amd64.deb` · `amd64.AppImage`

3.x에서 업그레이드하려면 전체 설치 파일을 받으세요. Linux에서는 AppImage를 포함해 bubblewrap 0.8 이상이 필요합니다.

macOS용 디스크 이미지는 임시 서명되었으며 Apple 공증을 받지 않았습니다.

**설정 → 정보**에서 업데이트를 확인하세요. Windows에서는 libmpv 해시가 일치하면 ‘경량 업데이트’를 선택합니다. macOS와 Linux에서는 전체 패키지를 다운로드합니다.

현재 GitHub에서 OpenPlayer를 내려받아 직접 설치할 수 있습니다. Microsoft Store(Windows)와 Flathub(Linux용 Flatpak)에도 배포할 계획이지만 아직 등록되지 않았습니다. 출시 후에는 해당 버전을 스토어나 소프트웨어 센터에서 업데이트할 수 있습니다.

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
