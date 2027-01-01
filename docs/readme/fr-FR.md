<p align="center">
  <a href="https://player.playones.com/"><img src="../../docs/assets/readme/openplayer-cinema.webp" alt="Site d’OpenPlayer · City of Glass au crépuscule" width="100%"></a>
</p>

<p align="center">
  <strong>OpenPlayer est un lecteur vidéo et audio open source pour Windows, macOS et Linux.</strong>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/v/release/AreChen/OpenPlayer?sort=semver&amp;display_name=tag&amp;label=release&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=github&amp;logoColor=white" alt="Release"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/github/downloads/AreChen/OpenPlayer/total?label=downloads&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Downloads"></a>
  <a href="#stars"><img src="https://img.shields.io/github/stars/AreChen/OpenPlayer?label=stars&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7" alt="Stars"></a>
  <a href="https://github.com/AreChen/OpenPlayer/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/AreChen/OpenPlayer/ci.yml?branch=main&amp;label=CI&amp;style=flat-square&amp;labelColor=302B3D&amp;color=7753B7&amp;logo=githubactions&amp;logoColor=white" alt="CI"></a>
  <a href="../../LICENSE"><img src="https://img.shields.io/badge/license-GPLv3-7753B7?style=flat-square&amp;labelColor=302B3D" alt="GPLv3"></a>
</p>

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/T%C3%A9l%C3%A9charger-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Télécharger"></a>
  <a href="https://player.playones.com/"><img src="https://img.shields.io/badge/Site_web-292436?style=for-the-badge&amp;logo=homepage&amp;logoColor=white" alt="Site web"></a>
  <a href="https://github.com/AreChen/openplayer-plugins"><img src="https://img.shields.io/badge/Extensions-292436?style=for-the-badge&amp;logo=webassembly&amp;logoColor=white" alt="Extensions"></a>
  <a href="../../docs/architecture/README.md"><img src="https://img.shields.io/badge/Documentation-292436?style=for-the-badge&amp;logo=readthedocs&amp;logoColor=white" alt="Documentation"></a>
  <a href="https://github.com/AreChen/OpenPlayer/issues"><img src="https://img.shields.io/badge/Signaler_un_bug-292436?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Signaler un bug"></a>
</p>

<p align="center">
  <a href="../../README.md"><img src="https://img.shields.io/badge/English-494458?style=flat" alt="English" height="24"></a>
  <a href="../../README.zh-CN.md"><img src="https://img.shields.io/badge/%E7%AE%80%E4%BD%93%E4%B8%AD%E6%96%87-494458?style=flat" alt="简体中文" height="24"></a>
  <a href="../../docs/readme/zh-Hant.md"><img src="https://img.shields.io/badge/%E7%B9%81%E9%AB%94%E4%B8%AD%E6%96%87-494458?style=flat" alt="繁體中文" height="24"></a>
  <a href="../../docs/readme/ja-JP.md"><img src="https://img.shields.io/badge/%E6%97%A5%E6%9C%AC%E8%AA%9E-494458?style=flat" alt="日本語" height="24"></a>
  <a href="../../docs/readme/ko-KR.md"><img src="https://img.shields.io/badge/%ED%95%9C%EA%B5%AD%EC%96%B4-494458?style=flat" alt="한국어" height="24"></a>
  <a href="../../docs/readme/es-ES.md"><img src="https://img.shields.io/badge/Espa%C3%B1ol-494458?style=flat" alt="Español" height="24"></a>
  <a href="../../docs/readme/pt-BR.md"><img src="https://img.shields.io/badge/Portugu%C3%AAs_%28Brasil%29-494458?style=flat" alt="Português (Brasil)" height="24"></a>
  <img src="https://img.shields.io/badge/%E2%9C%93_Fran%C3%A7ais-7753C5?style=flat" alt="✓ Français" height="24">
  <a href="../../docs/readme/de-DE.md"><img src="https://img.shields.io/badge/Deutsch-494458?style=flat" alt="Deutsch" height="24"></a>
</p>

## Points forts

| Fonction | Utilisation |
| --- | --- |
| **Lecture native** | Lisez vos fichiers MP4, MKV et WebM avec libmpv dans une interface native conçue avec Rust et GPUI Fast. Chargez des sous-titres externes, prévisualisez les scènes sur la barre de lecture et avancez image par image. |
| **Lecture en bac à sable** | Depuis la version 4.0, sous Windows, macOS et Linux, des processus aux droits limités assurent par défaut l’aperçu et la lecture des fichiers locaux. |
| **Qualité d’image** | Profitez du HDR sous Windows. Avec un GPU compatible, générez des images intermédiaires via LSFG4 ou XeFG et améliorez le rendu avec DLSS NR. |
| **Médiathèque** | Installez l’extension de médiathèque pour parcourir vos dossiers locaux, Jellyfin, OpenList et WebDAV. Reprenez un épisode là où vous l’avez laissé. |
| **Extensions** | Ajoutez l’IPTV, l’enregistrement et l’export de clips, ou créez vos propres outils en Rust et WebAssembly. |
| **Commandes par IA** | Connectez un assistant via MCP pour chercher dans les sous-titres, organiser des listes de lecture ou piloter chaque fenêtre séparément. |
| **Mosaïque vidéo** | Regardez jusqu’à 16 vidéos et flux en direct à la fois. Cliquez sur une vignette pour écouter son audio ou double-cliquez pour l’agrandir ou la réduire. |

## Aperçu

![Lecture d’Above the Clouds dans OpenPlayer avec la liste de lecture et la barre de progression](../../docs/assets/readme/openplayer-playlist.webp)

<details>
<summary>Afficher les dossiers et les aperçus vidéo de l’explorateur</summary>

![Afficher les dossiers et les aperçus vidéo de l’explorateur](../../docs/assets/readme/media-browser.webp)

</details>

## Pourquoi isoler aussi les miniatures ?

Ouvrir un dossier peut suffire pour que le décodeur lise une vidéo afin de créer une miniature. OpenPlayer lui transmet le fichier en lecture seule et limite ses accès en cas de défaillance. La lecture peut commencer sans analyse intégrale du fichier. Le bac à sable ne garantit pas l’innocuité des fichiers. Les flux réseau et les extensions elles-mêmes restent hors de son périmètre.

Windows partage les textures D3D11. Sur Mac et Linux, le rendu est indépendant des commandes de lecture pour éviter qu’une commande lente ne retarde l’image suivante. Lors de la lecture de la même vidéo 1080p30 sur le même ordinateur sous Linux, OpenPlayer 4.0.0 a utilisé environ 49 % de ressources processeur en moins que la version 3.10.5. Les résultats dépendent du matériel et des pilotes.

[Portée de la protection, mesures et mise à niveau](../releases/v4.0.0.md)

## Téléchargement

<p align="center">
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest"><img src="https://img.shields.io/badge/T%C3%A9l%C3%A9charger_la_derni%C3%A8re_version-7652C5?style=for-the-badge&amp;logo=github&amp;logoColor=white" alt="Télécharger la dernière version"></a>
  <a href="https://github.com/AreChen/OpenPlayer/releases/latest/download/release-assets.json"><img src="https://img.shields.io/badge/SHA--256-292436?style=for-the-badge&amp;logo=shieldsdotio&amp;logoColor=white" alt="SHA-256"></a>
</p>

Dans la rubrique **Assets** de la page de la version, choisissez le fichier d’installation selon la fin de son nom.

- **Windows x64** · `x64-setup.exe`
- **macOS** · Apple Silicon `arm64.dmg`
- **Linux x64** · `amd64.deb` · `amd64.AppImage`

Pour passer de la version 3.x à la version 4.0, utilisez le programme d’installation complet. Linux exige bubblewrap 0.8 ou ultérieur, y compris pour l’AppImage.

Les images disque pour macOS utilisent une signature ad hoc et ne sont pas notariées par Apple.

Recherchez les mises à jour dans **Paramètres → À propos**. Sous Windows, le lecteur choisit « Mise à jour allégée » si l’empreinte de libmpv correspond. macOS et Linux téléchargent le paquet complet.

Vous pouvez déjà télécharger et installer OpenPlayer directement depuis GitHub. Les versions destinées au Microsoft Store (Windows) et à Flathub (Flatpak pour Linux) sont prévues, mais pas encore disponibles. Le magasin d’applications ou la logithèque en assurera les mises à jour.

## Extensions

Ouvrez **Paramètres → Extensions → Découvrir**, choisissez une extension et vérifiez ses autorisations. Le catalogue filtre les résultats selon le système et l’architecture. Les nouvelles extensions sont activées à l’installation.

Connectez-vous à Jellyfin avec **Médiathèque**, transcrivez le son en local avec **Sous-titres par IA** ou créez un GIF avec **Export vidéo** et FFmpeg.

[Extensions officielles](https://github.com/AreChen/openplayer-plugins) · [Rust SDK 3](../../docs/plugins/native-sdk.md) · [Plugin CLI](../../tools/plugin-cli/README.md)

## Assistants IA

L’accès IA est désactivé par défaut. Activez-le dans **Paramètres → Accès IA**, puis choisissez Codex, Claude Code, OpenCode ou Pi. Pi nécessite un adaptateur MCP compatible.

> Crée une liste de lecture avec les vidéos de mon dossier de cours, dans l’ordre des leçons.

> Lis les sous-titres de cet épisode et résume-le avec des repères temporels.

> Trouve quatre chaînes d’info dans ma liste IPTV et affiche-les en mosaïque 2 × 2.

Les assistants connectés peuvent accéder aux médias locaux et à l’historique. Le client peut envoyer du contenu à un modèle distant. [MCP & Agent Skills](../../docs/architecture/control-3.md)

## Développement

Installez la chaîne d’outils Rust indiquée dans le dépôt et les fichiers de développement de libmpv pour votre système. À la racine du dépôt, exécutez la commande suivante.

```sh
cargo run --locked -p openplayer-desktop -- "/path/to/video.mp4"
```

[Guide de compilation](../../docs/architecture/README.md#build) · [Feuille de route](../../docs/architecture/roadmap.md) · [Contribuer](../../CONTRIBUTING.md) · [Issues](https://github.com/AreChen/OpenPlayer/issues)

## Contributeurs

<a href="https://github.com/AreChen/OpenPlayer/graphs/contributors"><img src="https://contrib.rocks/image?repo=AreChen/OpenPlayer&amp;columns=12" alt="Contributeurs"></a>

[Tous les contributeurs](https://github.com/AreChen/OpenPlayer/graphs/contributors) · [Participer à la traduction](../../CONTRIBUTING.md) · [contrib.rocks](https://contrib.rocks/)

<a name="stars"></a>

## Évolution des étoiles

<a href="https://www.star-history.com/?repos=AreChen%2FOpenPlayer&amp;type=date&amp;legend=top-left">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left&amp;theme=dark">
    <img src="https://api.star-history.com/chart?repos=AreChen/OpenPlayer&amp;type=date&amp;legend=top-left" width="720" alt="Évolution des étoiles · AreChen/OpenPlayer">
  </picture>
</a>

## Licence

[GPLv3](../../LICENSE)
