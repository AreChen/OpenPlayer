<p align="center">
  <a href="https://player.playones.com/"><img src="../../docs/assets/readme/openplayer-cinema.webp" alt="OpenPlayer-Website – City of Glass in der Abenddämmerung" width="100%"></a>
</p>

<p align="center">
  <strong>OpenPlayer ist ein quelloffener Video- und Audioplayer für Windows, macOS und Linux.</strong>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/v/release/AreChen/OpenPlayer?sort=semver&amp;display_name=tag&amp;label=release&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=github&amp;logoColor=white" alt="Release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/downloads/AreChen/OpenPlayer/total?label=downloads&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Downloads"></a>
  <a href="#stars"><img src="https://img.shields.io/github/stars/AreChen/OpenPlayer?label=stars&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Stars"></a>
  <a href="https://github.com/AreChen/OpenPlayer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AreChen/OpenPlayer/ci.yml?branch=main&amp;label=CI&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=githubactions&amp;logoColor=white" alt="CI"></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-7753B7?style=flat-square&amp;labelColor=302B3D" alt="GPLv3"></a>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/Download-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Download"></a>
  <a href="https://player.playones.com/"><img src="https://img.shields.io/badge/Website-292436?style=for-the-badge&amp;logo=homepage&amp;logoColor=white" alt="Website"></a>
  <a href="https://github.com/AreChen/openplayer-plugins"><img src="https://img.shields.io/badge/Plugins-292436?style=for-the-badge&amp;logo=webassembly&amp;logoColor=white" alt="Plugins"></a>
  <a href="../../docs/architecture/README.md"><img src="https://img.shields.io/badge/Dokumentation-292436?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="Dokumentation"></a>
  <a href="https://github.com/AreChen/OpenPlayer/issues"><img src="https://img.shields.io/badge/Fehler_melden-292436?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Fehler melden"></a>
</p>

<p align="center">
  <a href="../../README.md"><img src="https://img.shields.io/badge/English-494458?style=flat" alt="English" height="24"></a>
  <a href="../../README.zh-CN.md"><img src="https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-494458?style=flat" alt="简体中文" height="24"></a>
  <a href="../../docs/readme/zh-Hant.md"><img src="https://img.shields.io/badge/%E7%B9%81%E9%AB%94%E4%B8%AD%E6%96%87-494458?style=flat" alt="繁體中文" height="24"></a>
  <a href="../../docs/readme/ja-JP.md"><img src="https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-494458?style=flat" alt="日本語" height="24"></a>
  <a href="../../docs/readme/ko-KR.md"><img src="https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-494458?style=flat" alt="한국어" height="24"></a>
  <a href="../../docs/readme/es-ES.md"><img src="https://img.shields.io/badge/Espa%C3%B1ol-494458?style=flat" alt="Español" height="24"></a>
  <a href="../../docs/readme/pt-BR.md"><img src="https://img.shields.io/badge/Portugu%C3%AAs_%28Brasil%29-494458?style=flat" alt="Português (Brasil)" height="24"></a>
  <a href="../../docs/readme/fr-FR.md"><img src="https://img.shields.io/badge/Fran%C3%A7ais-494458?style=flat" alt="Français" height="24"></a>
  <img src="https://img.shields.io/badge/%E2%9C%93_Deutsch-7753C5?style=flat" alt="✓ Deutsch" height="24">
</p>

## Funktionen

| Funktion | Anwendung |
| --- | --- |
| **Native Wiedergabe** | Spiele MP4-, MKV- und WebM-Dateien mit libmpv ab. In der nativen Oberfläche aus Rust und GPUI Fast kannst du externe Untertitel laden, Szenen auf der Zeitleiste vorab ansehen und Bild für Bild weitergehen. |
| **Wiedergabe in der Sandbox** | Ab 4.0 laufen lokale Vorschau und Wiedergabe unter Windows, macOS und Linux standardmäßig in Prozessen mit eingeschränkten Rechten. |
| **Bildqualität** | Unter Windows steht die HDR-Ausgabe zur Verfügung. Mit passender Hardware erzeugen LSFG4 oder XeFG Zwischenbilder und DLSS NR verbessert die Bildqualität. |
| **Mediathek** | Durchsuche mit dem Mediathek-Plugin lokale Ordner, Jellyfin, OpenList und WebDAV. Setze Folgen dort fort, wo du aufgehört hast. |
| **Erweiterungen** | Ergänze IPTV, Aufnahme und Clip-Export oder entwickle eigene Werkzeuge mit Rust und WebAssembly. |
| **KI-Steuerung** | Verbinde einen Assistenten über MCP, um Untertitel zu durchsuchen, Wiedergabelisten zu erstellen und einzelne Fenster zu steuern. |
| **Videowand** | Sieh dir bis zu 16 Videos und Livestreams gleichzeitig an. Ein Klick wählt den Ton, ein Doppelklick vergrößert oder verkleinert die Ansicht. |

## Einblicke

![OpenPlayer spielt Above the Clouds mit geöffneter Wiedergabeliste und sichtbarer Zeitleiste ab](../../docs/assets/readme/openplayer-playlist.webp)

<details>
<summary>Ordner und Videovorschauen im Medienbrowser anzeigen</summary>

![Ordner und Videovorschauen im Medienbrowser anzeigen](../../docs/assets/readme/media-browser.webp)

</details>

## Warum auch Vorschaubilder isolieren?

Schon beim Öffnen eines Ordners kann ein Decoder Videos für die Vorschau einlesen. OpenPlayer gibt dem eingeschränkten Prozess nur Lesezugriff auf die jeweilige Datei. So bleibt der Zugriff bei einem Decoderfehler begrenzt und die Wiedergabe kann ohne vollständigen Scan beginnen. Die Sandbox garantiert keine sicheren Dateien. Netzwerkstreams und die Plugins selbst sind ausgenommen.

Windows nutzt gemeinsam verwendete D3D11-Texturen. Auf dem Mac und unter Linux sind Bildausgabe und Wiedergabesteuerung getrennt, damit langsame Befehle das nächste Bild nicht verzögern. Beim Abspielen desselben 1080p30-Videos auf demselben Linux-Rechner war die CPU-Last mit OpenPlayer 4.0.0 rund 49 % geringer als mit 3.10.5. Die Ergebnisse hängen von Hardware und Treiber ab.

[Schutzumfang, Messwerte und Upgrade](../releases/v4.0.0.md)

## Download

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/Neueste_Version_herunterladen-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Neueste Version herunterladen"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
</p>

Wähle auf der Release-Seite unter **Assets** das Installationspaket anhand der Endung des Dateinamens aus.

- **Windows x64** · `x64-setup.exe`
- **macOS** · Apple Silicon `arm64.dmg`
- **Linux x64** · `amd64.deb` · `amd64.AppImage`

Für den Wechsel von 3.x das vollständige Installationspaket verwenden. Linux benötigt auch für das AppImage bubblewrap ab Version 0.8.

Die macOS-Disk-Images sind ad hoc signiert und wurden von Apple nicht notarisiert.

Suche unter **Einstellungen → Über** nach Updates. Unter Windows wählt der Player „Kompaktes Update“, wenn die Prüfsumme von libmpv übereinstimmt. macOS und Linux laden das vollständige Paket herunter.

Du kannst OpenPlayer direkt von GitHub herunterladen und installieren. Versionen für den Microsoft Store (Windows) und Flathub (Flatpak für Linux) sind geplant, aber noch nicht verfügbar. Künftig soll der Store oder das Softwarecenter die Updates für diese Versionen übernehmen.

## Plugins

Öffne **Einstellungen → Plugins → Entdecken**, wähle ein Plugin und prüfe die Berechtigungen. Der Katalog filtert nach Betriebssystem und Architektur. Neue Plugins sind nach der Installation aktiviert.

Verbinde dich über **Mediathek** mit Jellyfin, transkribiere Audio lokal mit **KI-Untertitel** oder erstelle mit **Videoexport** und FFmpeg ein GIF.

[Offizielle Plugins](https://github.com/AreChen/openplayer-plugins) · [Rust SDK 3](../../docs/plugins/native-sdk.md) · [Plugin CLI](../../tools/plugin-cli/README.md)

## KI-Assistenten

Der KI-Zugriff ist standardmäßig deaktiviert. Aktiviere ihn unter **Einstellungen → KI-Zugriff** und wähle Codex, Claude Code, OpenCode oder Pi. Pi benötigt einen kompatiblen MCP-Adapter.

> Erstelle aus den Videos im Kursordner eine Wiedergabeliste in der Reihenfolge der Lektionen.

> Lies die Untertitel dieser Folge und fasse sie mit Zeitmarken zusammen.

> Suche vier Nachrichtensender in meiner IPTV-Liste und öffne sie in einem 2 × 2-Raster.

Verbundene Assistenten können auf lokale Medien und den Verlauf zugreifen. Der Client kann Inhalte an ein Cloud-Modell senden. [MCP & Agent Skills](../../docs/architecture/control-3.md)

## Entwicklung

Installiere die im Repository festgelegte Rust-Toolchain und die libmpv-Entwicklungsdateien für dein System. Führe im Stammverzeichnis des Repositorys diesen Befehl aus.

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
```

[Build-Anleitung](../../docs/architecture/README.md#build) · [Roadmap](../../docs/architecture/roadmap.md) · [Mitwirken](../../CONTRIBUTING.md) · [Issues](https://github.com/AreChen/OpenPlayer/issues)

## Mitwirkende

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer&amp;columns=12" alt="Mitwirkende"></a>

[Alle Mitwirkenden](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [Bei der Übersetzung helfen](../../CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

<a name="stars"></a>

## Sterne im Zeitverlauf

<a href="https://www.star-history.com/?repos=AreChen%2FOpenPlayer&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left&amp;theme=dark">
    <img src="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left" width="720" alt="Sterne im Zeitverlauf · AreChen/OpenPlayer">
  </picture>
</a>

## Lizenz

[GPLv3](../../LICENSE)
