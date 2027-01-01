<p align="center">
  <a href="https://player.playones.com/"><img src="../../docs/assets/readme/openplayer-cinema.webp" alt="Sitio de OpenPlayer · City of Glass al atardecer" width="100%"></a>
</p>

<p align="center">
  <strong>OpenPlayer es un reproductor de vídeo y audio de código abierto para Windows, macOS y Linux.</strong>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/v/release/AreChen/OpenPlayer?sort=semver&amp;display_name=tag&amp;label=release&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=github&amp;logoColor=white" alt="Release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/downloads/AreChen/OpenPlayer/total?label=downloads&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Downloads"></a>
  <a href="#stars"><img src="https://img.shields.io/github/stars/AreChen/OpenPlayer?label=stars&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Stars"></a>
  <a href="https://github.com/AreChen/OpenPlayer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AreChen/OpenPlayer/ci.yml?branch=main&amp;label=CI&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=githubactions&amp;logoColor=white" alt="CI"></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-7753B7?style=flat-square&amp;labelColor=302B3D" alt="GPLv3"></a>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/Descargar-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Descargar"></a>
  <a href="https://player.playones.com/"><img src="https://img.shields.io/badge/Web-292436?style=for-the-badge&amp;logo=homepage&amp;logoColor=white" alt="Web"></a>
  <a href="https://github.com/AreChen/openplayer-plugins"><img src="https://img.shields.io/badge/Plugins-292436?style=for-the-badge&amp;logo=webassembly&amp;logoColor=white" alt="Plugins"></a>
  <a href="../../docs/architecture/README.md"><img src="https://img.shields.io/badge/Documentaci%C3%B3n-292436?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="Documentación"></a>
  <a href="https://github.com/AreChen/OpenPlayer/issues"><img src="https://img.shields.io/badge/Incidencias-292436?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Incidencias"></a>
</p>

<p align="center">
  <a href="../../README.md"><img src="https://img.shields.io/badge/English-494458?style=flat" alt="English" height="24"></a>
  <a href="../../README.zh-CN.md"><img src="https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-494458?style=flat" alt="简体中文" height="24"></a>
  <a href="../../docs/readme/zh-Hant.md"><img src="https://img.shields.io/badge/%E7%B9%81%E9%AB%94%E4%B8%AD%E6%96%87-494458?style=flat" alt="繁體中文" height="24"></a>
  <a href="../../docs/readme/ja-JP.md"><img src="https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-494458?style=flat" alt="日本語" height="24"></a>
  <a href="../../docs/readme/ko-KR.md"><img src="https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-494458?style=flat" alt="한국어" height="24"></a>
  <img src="https://img.shields.io/badge/%E2%9C%93_Espa%C3%B1ol-7753C5?style=flat" alt="✓ Español" height="24">
  <a href="../../docs/readme/pt-BR.md"><img src="https://img.shields.io/badge/Portugu%C3%AAs_%28Brasil%29-494458?style=flat" alt="Português (Brasil)" height="24"></a>
  <a href="../../docs/readme/fr-FR.md"><img src="https://img.shields.io/badge/Fran%C3%A7ais-494458?style=flat" alt="Français" height="24"></a>
  <a href="../../docs/readme/de-DE.md"><img src="https://img.shields.io/badge/Deutsch-494458?style=flat" alt="Deutsch" height="24"></a>
</p>

## Funciones principales

| Función | Qué puedes hacer |
| --- | --- |
| **Reproducción nativa** | Reproduce archivos MP4, MKV y WebM con libmpv en una interfaz nativa creada con Rust y GPUI Fast. Carga subtítulos externos, previsualiza escenas en la barra de progreso y avanza fotograma a fotograma. |
| **Reproducción aislada** | Desde la versión 4.0, Windows, macOS y Linux usan por defecto procesos con permisos limitados para la vista previa y la reproducción local. |
| **Calidad de imagen** | Disfruta de HDR en Windows. Con hardware compatible, genera fotogramas con LSFG4 o XeFG y mejora la imagen con DLSS NR. |
| **Biblioteca** | Instala el plugin de biblioteca para explorar carpetas locales, Jellyfin, OpenList y WebDAV. Retoma el episodio donde lo dejaste. |
| **Extensiones** | Añade IPTV, grabación o exportación de clips. También puedes crear herramientas con Rust y WebAssembly. |
| **Control con IA** | Conecta un asistente por MCP para buscar en los subtítulos, ordenar listas y controlar cada ventana por separado. |
| **Vista múltiple** | Ve hasta 16 vídeos y emisiones a la vez. Haz clic en un vídeo para escuchar su audio y doble clic para ampliarlo o restaurarlo. |

## Capturas de pantalla

![OpenPlayer reproduce Above the Clouds con la lista de reproducción y la barra de progreso visibles](../../docs/assets/readme/openplayer-playlist.webp)

<details>
<summary>Ver el explorador con carpetas y vistas previas de los vídeos</summary>

![Ver el explorador con carpetas y vistas previas de los vídeos](../../docs/assets/readme/media-browser.webp)

</details>

## ¿Por qué aislar también las miniaturas?

Con solo abrir una carpeta, el decodificador puede leer un vídeo para generar una miniatura. OpenPlayer entrega el archivo en modo de solo lectura y limita el acceso del proceso en caso de fallo. La reproducción puede empezar sin analizar todo el archivo. El aislamiento no garantiza que un archivo sea seguro. Las transmisiones de red y los propios complementos quedan fuera de su alcance.

Windows comparte texturas D3D11. En Mac y Linux el renderizado y los controles de reproducción funcionan por separado para evitar que una orden lenta retrase el siguiente fotograma. Al reproducir el mismo vídeo 1080p30 en el mismo equipo con Linux, OpenPlayer 4.0.0 usó alrededor de un 49 % menos de CPU que la versión 3.10.5. El resultado depende del equipo y los controladores.

[Protección, pruebas de rendimiento y actualización](../releases/v4.0.0.md)

## Descargar

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/Descargar_la_%C3%BAltima_versi%C3%B3n-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Descargar la última versión"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
</p>

En la sección **Assets** de la página de la versión, elige el instalador según el final del nombre del archivo.

- **Windows x64** · `x64-setup.exe`
- **macOS** · Apple Silicon `arm64.dmg`
- **Linux x64** · `amd64.deb` · `amd64.AppImage`

Para actualizar desde 3.x, usa el instalador completo. Linux requiere bubblewrap 0.8 o posterior, incluso con AppImage.

Las imágenes de disco para macOS llevan una firma ad hoc y no están notarizadas por Apple.

Busca actualizaciones en **Ajustes → Acerca de**. En Windows, si coincide el hash de libmpv, se selecciona «Actualización ligera». En macOS y Linux se descarga el paquete completo.

Ya puedes descargar e instalar OpenPlayer directamente desde GitHub. Tenemos previsto publicarlo en Microsoft Store (Windows) y Flathub (Flatpak para Linux), pero aún no está disponible en estas tiendas. Esas versiones se actualizarán desde la tienda o el centro de software.

## Ecosistema de plugins

Abre **Ajustes → Plugins → Descubrir**, elige un plugin y revisa los permisos. El catálogo filtra los resultados según el sistema y la arquitectura. Los plugins nuevos se activan al instalarlos.

Conéctate a Jellyfin con **Biblioteca multimedia**, transcribe audio en tu equipo con **Subtítulos con IA** o crea un GIF con **Exportar vídeo** y FFmpeg.

[Plugins oficiales](https://github.com/AreChen/openplayer-plugins) · [Rust SDK 3](../../docs/plugins/native-sdk.md) · [Plugin CLI](../../tools/plugin-cli/README.md)

## Asistentes de IA

El acceso de IA está desactivado de forma predeterminada. Actívalo en **Ajustes → Acceso a IA** y elige Codex, Claude Code, OpenCode o Pi. Pi necesita un adaptador MCP compatible.

> Crea una lista con los vídeos de mi carpeta del curso en el orden de las clases.

> Lee los subtítulos de este episodio y resúmelo con marcas de tiempo.

> Busca cuatro canales de noticias en mi lista IPTV y ábrelos en una cuadrícula de 2 × 2.

Los asistentes conectados pueden acceder a los archivos locales y al historial. El cliente puede enviar contenido a un modelo en la nube. [MCP & Agent Skills](../../docs/architecture/control-3.md)

## Desarrollo

Instala la versión de Rust indicada en el repositorio y los archivos de desarrollo de libmpv para tu sistema. Ejecuta este comando desde la raíz del repositorio.

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
```

[Guía de compilación](../../docs/architecture/README.md#build) · [Hoja de ruta](../../docs/architecture/roadmap.md) · [Cómo contribuir](../../CONTRIBUTING.md) · [Issues](https://github.com/AreChen/OpenPlayer/issues)

## Colaboradores

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer&amp;columns=12" alt="Colaboradores"></a>

[Todos los colaboradores](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [Ayuda a traducir](../../CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

<a name="stars"></a>

## Evolución de las estrellas

<a href="https://www.star-history.com/?repos=AreChen%2FOpenPlayer&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left&amp;theme=dark">
    <img src="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left" width="720" alt="Evolución de las estrellas · AreChen/OpenPlayer">
  </picture>
</a>

## Licencia

[GPLv3](../../LICENSE)
