<p align="center">
  <a href="https://player.playones.com/"><img src="../../docs/assets/readme/openplayer-cinema.webp" alt="Site do OpenPlayer · City of Glass ao anoitecer" width="100%"></a>
</p>

<p align="center">
  <strong>O OpenPlayer é um reprodutor de vídeo e áudio de código aberto para Windows, macOS e Linux.</strong>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/v/release/AreChen/OpenPlayer?sort=semver&amp;display_name=tag&amp;label=release&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=github&amp;logoColor=white" alt="Release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/downloads/AreChen/OpenPlayer/total?label=downloads&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Downloads"></a>
  <a href="#stars"><img src="https://img.shields.io/github/stars/AreChen/OpenPlayer?label=stars&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Stars"></a>
  <a href="https://github.com/AreChen/OpenPlayer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AreChen/OpenPlayer/ci.yml?branch=main&amp;label=CI&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=githubactions&amp;logoColor=white" alt="CI"></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-7753B7?style=flat-square&amp;labelColor=302B3D" alt="GPLv3"></a>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/Baixar-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Baixar"></a>
  <a href="https://player.playones.com/"><img src="https://img.shields.io/badge/Site-292436?style=for-the-badge&amp;logo=homepage&amp;logoColor=white" alt="Site"></a>
  <a href="https://github.com/AreChen/openplayer-plugins"><img src="https://img.shields.io/badge/Plugins-292436?style=for-the-badge&amp;logo=webassembly&amp;logoColor=white" alt="Plugins"></a>
  <a href="../../docs/architecture/README.md"><img src="https://img.shields.io/badge/Documenta%C3%A7%C3%A3o-292436?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="Documentação"></a>
  <a href="https://github.com/AreChen/OpenPlayer/issues"><img src="https://img.shields.io/badge/Relatar_problema-292436?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Relatar problema"></a>
</p>

<p align="center">
  <a href="../../README.md"><img src="https://img.shields.io/badge/English-494458?style=flat" alt="English" height="24"></a>
  <a href="../../README.zh-CN.md"><img src="https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-494458?style=flat" alt="简体中文" height="24"></a>
  <a href="../../docs/readme/zh-Hant.md"><img src="https://img.shields.io/badge/%E7%B9%81%E9%AB%94%E4%B8%AD%E6%96%87-494458?style=flat" alt="繁體中文" height="24"></a>
  <a href="../../docs/readme/ja-JP.md"><img src="https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-494458?style=flat" alt="日本語" height="24"></a>
  <a href="../../docs/readme/ko-KR.md"><img src="https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-494458?style=flat" alt="한국어" height="24"></a>
  <a href="../../docs/readme/es-ES.md"><img src="https://img.shields.io/badge/Espa%C3%B1ol-494458?style=flat" alt="Español" height="24"></a>
  <img src="https://img.shields.io/badge/%E2%9C%93_Portugu%C3%AAs_%28Brasil%29-7753C5?style=flat" alt="✓ Português (Brasil)" height="24">
  <a href="../../docs/readme/fr-FR.md"><img src="https://img.shields.io/badge/Fran%C3%A7ais-494458?style=flat" alt="Français" height="24"></a>
  <a href="../../docs/readme/de-DE.md"><img src="https://img.shields.io/badge/Deutsch-494458?style=flat" alt="Deutsch" height="24"></a>
</p>

## Destaques

| Recurso | Como usar |
| --- | --- |
| **Reprodução nativa** | Reproduza arquivos MP4, MKV e WebM com libmpv em uma interface nativa feita com Rust e GPUI Fast. Carregue legendas externas, veja prévias na barra de progresso e avance quadro a quadro. |
| **Reprodução isolada** | A partir da versão 4.0, Windows, macOS e Linux usam por padrão processos com permissões restritas para prévias e reprodução local. |
| **Qualidade da imagem** | Use a saída HDR no Windows. Com hardware compatível, gere quadros com LSFG4 ou XeFG e aprimore a imagem com DLSS NR. |
| **Biblioteca** | Instale o plugin de biblioteca para explorar pastas locais, Jellyfin, OpenList e WebDAV. Continue um episódio de onde parou. |
| **Extensões** | Adicione IPTV, gravação ou exportação de clipes. Crie suas próprias ferramentas em Rust e WebAssembly. |
| **Controle por IA** | Conecte um assistente via MCP para pesquisar nas legendas, organizar listas de reprodução e controlar cada janela separadamente. |
| **Mosaico de vídeos** | Assista a até 16 vídeos e transmissões em conjunto. Clique para ouvir o áudio de uma tela ou clique duas vezes para ampliar e restaurar. |

## Telas do aplicativo

![OpenPlayer reproduzindo Above the Clouds com a lista de reprodução e a barra de progresso visíveis](../../docs/assets/readme/openplayer-playlist.webp)

<details>
<summary>Ver pastas e prévias de vídeos no navegador de mídia</summary>

![Ver pastas e prévias de vídeos no navegador de mídia](../../docs/assets/readme/media-browser.webp)

</details>

## Por que isolar até as miniaturas?

Só de abrir uma pasta, o decodificador já pode ler um vídeo para criar uma miniatura. O OpenPlayer entrega o arquivo em modo somente leitura e limita o acesso do processo em caso de falha. A reprodução pode começar sem verificar o arquivo inteiro. O isolamento não garante que o arquivo seja seguro. Transmissões de rede e os próprios plugins ficam fora dessa proteção.

O Windows compartilha texturas D3D11. No Mac e no Linux, a renderização e o controle da reprodução funcionam separadamente para que um comando lento não atrase o próximo quadro. Ao reproduzir o mesmo vídeo em 1080p30 no mesmo computador com Linux, o OpenPlayer 4.0.0 usou cerca de 49% menos CPU que a versão 3.10.5. O resultado varia conforme o hardware e os drivers.

[Proteção, testes de desempenho e atualização](../releases/v4.0.0.md)

## Baixar

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/Baixar_a_vers%C3%A3o_mais_recente-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Baixar a versão mais recente"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
</p>

Na seção **Assets** da página da versão, escolha o instalador pelo final do nome do arquivo.

- **Windows x64** · `x64-setup.exe`
- **macOS** · Apple Silicon `arm64.dmg`
- **Linux x64** · `amd64.deb` · `amd64.AppImage`

Para atualizar da versão 3.x, use o instalador completo. O Linux exige bubblewrap 0.8 ou superior, inclusive para o AppImage.

As imagens de disco para macOS usam assinatura ad hoc e não foram autenticadas pela Apple.

Verifique se há atualizações em **Configurações → Sobre**. No Windows, o player seleciona “Atualização leve” quando o hash da libmpv coincide. O macOS e o Linux baixam o pacote completo.

Você já pode baixar e instalar o OpenPlayer diretamente pelo GitHub. Planejamos publicar o aplicativo na Microsoft Store (Windows) e no Flathub (Flatpak para Linux), mas essas versões ainda não estão disponíveis. A loja ou a central de aplicativos cuidará das atualizações dessas versões.

## Ecossistema de plugins

Abra **Configurações → Plugins → Descobrir**, escolha um plugin e confira as permissões. O catálogo filtra os resultados por sistema e arquitetura. Os novos plugins são ativados na instalação.

Use **Biblioteca de mídia** para se conectar ao Jellyfin, **Legendas com IA** para transcrever áudio no dispositivo ou **Exportar vídeo** com FFmpeg para criar um GIF.

[Plugins oficiais](https://github.com/AreChen/openplayer-plugins) · [Rust SDK 3](../../docs/plugins/native-sdk.md) · [Plugin CLI](../../tools/plugin-cli/README.md)

## Assistentes de IA

O acesso da IA vem desativado. Ative em **Configurações → Acesso de IA** e escolha Codex, Claude Code, OpenCode ou Pi. O Pi precisa de um adaptador MCP compatível.

> Crie uma lista com os vídeos da pasta do curso na ordem das aulas.

> Leia as legendas deste episódio e faça um resumo com marcações de tempo.

> Encontre quatro canais de notícias na minha lista IPTV e abra todos em um mosaico de 2 × 2.

Os assistentes conectados têm acesso à mídia local e ao histórico. O cliente pode enviar conteúdo a modelos na nuvem. [MCP & Agent Skills](../../docs/architecture/control-3.md)

## Desenvolvimento

Instale a versão do Rust especificada pelo projeto e os arquivos de desenvolvimento da libmpv para seu sistema. Na raiz do repositório, execute

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
```

[Guia de compilação](../../docs/architecture/README.md#build) · [Roteiro](../../docs/architecture/roadmap.md) · [Como contribuir](../../CONTRIBUTING.md) · [Issues](https://github.com/AreChen/OpenPlayer/issues)

## Colaboradores

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer&amp;columns=12" alt="Colaboradores"></a>

[Todos os colaboradores](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [Ajude a traduzir](../../CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

<a name="stars"></a>

## Histórico de estrelas

<a href="https://www.star-history.com/?repos=AreChen%2FOpenPlayer&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left&amp;theme=dark">
    <img src="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left" width="720" alt="Histórico de estrelas · AreChen/OpenPlayer">
  </picture>
</a>

## Licença

[GPLv3](../../LICENSE)
