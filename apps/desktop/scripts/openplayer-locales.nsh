; Supplemental translations for full setup, in-app updates and shell integration.
!insertmacro MUI_LANGUAGE "TradChinese"
!insertmacro MUI_LANGUAGE "Japanese"
!insertmacro MUI_LANGUAGE "Korean"
!insertmacro MUI_LANGUAGE "Spanish"
!insertmacro MUI_LANGUAGE "PortugueseBR"
!insertmacro MUI_LANGUAGE "French"
!insertmacro MUI_LANGUAGE "German"

; TradChinese
LangString McpUnavailable ${LANG_TRADCHINESE} "無法更新 OpenPlayer MCP 橋接程式。請中斷用戶端連線後重試。"
LangString PluginPackageType ${LANG_TRADCHINESE} "OpenPlayer 外掛套件"
LangString PluginPreviewInstall ${LANG_TRADCHINESE} "使用 OpenPlayer 預覽並安裝"
LangString PluginPreviewFailure ${LANG_TRADCHINESE} "無法安裝外掛套件預覽元件。請關閉檔案總管的預覽窗格後重試。"
LangString OpenPlayerFilesUnavailable ${LANG_TRADCHINESE} "Windows 無法存取 OpenPlayer 程式檔案。請先關閉播放器，再選取「重試」。"
LangString ThumbnailInstallFailed ${LANG_TRADCHINESE} "無法安裝檔案總管縮圖元件。請重試或取消勾選此元件。"
LangString OpenPlayerFinishLaunch ${LANG_TRADCHINESE} "立即開啟 OpenPlayer"
LangString OpenPlayerFinishDefault ${LANG_TRADCHINESE} "在 Windows 設定中選擇預設應用程式"
LangString OpenPlayerComponent ${LANG_TRADCHINESE} "OpenPlayer 播放器及內建媒體瀏覽器。"
LangString OpenPlayerThumbnails ${LANG_TRADCHINESE} "檔案總管縮圖"
LangString OpenPlayerThumbnailsMissing ${LANG_TRADCHINESE} "檔案總管縮圖（需要媒體功能套件）"
LangString OpenPlayerThumbnailsDescription ${LANG_TRADCHINESE} "透過 Windows 解碼器，為 MP4、M4V、MOV、MKV 與 WebM 選取清晰畫面。保留第三方縮圖提供者和預設應用程式。"
LangString OpenPlayerUpdateTitle ${LANG_TRADCHINESE} "更新 OpenPlayer"
LangString OpenPlayerUpdateText ${LANG_TRADCHINESE} "繼續安裝 OpenPlayer ${PRODUCT_VERSION}。安裝程式會關閉執行中的播放器，並保留設定、播放記錄和我的最愛。"
LangString OpenPlayerUpdateNotInstalled ${LANG_TRADCHINESE} "找不到已安裝的 OpenPlayer。"
LangString OpenPlayerSetupRunning ${LANG_TRADCHINESE} "請關閉另一個 OpenPlayer 安裝視窗後重試。"
!ifdef LITE_UPDATE
LangString OpenPlayerLiteOnly ${LANG_TRADCHINESE} "此檔案僅供應用程式內更新。手動安裝請下載完整的 OpenPlayer 安裝程式。"
!else
LangString OpenPlayerMpvError ${LANG_TRADCHINESE} "無法解壓縮或驗證 libmpv。請檢查磁碟空間後重試。"
!endif

; Japanese
LangString McpUnavailable ${LANG_JAPANESE} "OpenPlayer MCP ブリッジを更新できません。クライアントの接続を切ってから再試行してください。"
LangString PluginPackageType ${LANG_JAPANESE} "OpenPlayer プラグインパッケージ"
LangString PluginPreviewInstall ${LANG_JAPANESE} "OpenPlayer でプレビューしてインストール"
LangString PluginPreviewFailure ${LANG_JAPANESE} "プラグインのプレビュー機能をインストールできません。エクスプローラーのプレビューウィンドウを閉じてから再試行してください。"
LangString OpenPlayerFilesUnavailable ${LANG_JAPANESE} "Windows が OpenPlayer のファイルにアクセスできません。プレーヤーを閉じて「再試行」を選んでください。"
LangString ThumbnailInstallFailed ${LANG_JAPANESE} "エクスプローラーのサムネイル機能をインストールできません。再試行するか、この項目を外してください。"
LangString OpenPlayerFinishLaunch ${LANG_JAPANESE} "今すぐ OpenPlayer を起動"
LangString OpenPlayerFinishDefault ${LANG_JAPANESE} "Windows の設定で既定のアプリを選択"
LangString OpenPlayerComponent ${LANG_JAPANESE} "メディアブラウザーを内蔵した OpenPlayer です。"
LangString OpenPlayerThumbnails ${LANG_JAPANESE} "エクスプローラーのサムネイル"
LangString OpenPlayerThumbnailsMissing ${LANG_JAPANESE} "エクスプローラーのサムネイル（Media Feature Pack が必要）"
LangString OpenPlayerThumbnailsDescription ${LANG_JAPANESE} "Windows のコーデックで MP4、M4V、MOV、MKV、WebM の鮮明なフレームを選びます。他のサムネイル機能や既定のアプリは変更しません。"
LangString OpenPlayerUpdateTitle ${LANG_JAPANESE} "OpenPlayer を更新"
LangString OpenPlayerUpdateText ${LANG_JAPANESE} "OpenPlayer ${PRODUCT_VERSION} のインストールを続けます。起動中のプレーヤーを終了しますが、設定、再生履歴、お気に入りは保持されます。"
LangString OpenPlayerUpdateNotInstalled ${LANG_JAPANESE} "インストール済みの OpenPlayer が見つかりません。"
LangString OpenPlayerSetupRunning ${LANG_JAPANESE} "別の OpenPlayer セットアップ画面を閉じてから再試行してください。"
!ifdef LITE_UPDATE
LangString OpenPlayerLiteOnly ${LANG_JAPANESE} "このファイルはアプリ内更新専用です。手動でインストールする場合は完全版のインストーラーをダウンロードしてください。"
!else
LangString OpenPlayerMpvError ${LANG_JAPANESE} "libmpv の展開または検証に失敗しました。空き容量を確認してから再試行してください。"
!endif

; Korean
LangString McpUnavailable ${LANG_KOREAN} "OpenPlayer MCP 브리지를 업데이트할 수 없습니다. 클라이언트 연결을 끊고 다시 시도하세요."
LangString PluginPackageType ${LANG_KOREAN} "OpenPlayer 플러그인 패키지"
LangString PluginPreviewInstall ${LANG_KOREAN} "OpenPlayer에서 미리 보기 및 설치"
LangString PluginPreviewFailure ${LANG_KOREAN} "플러그인 미리 보기를 설치할 수 없습니다. 파일 탐색기의 미리 보기 창을 닫고 다시 시도하세요."
LangString OpenPlayerFilesUnavailable ${LANG_KOREAN} "Windows에서 OpenPlayer 파일에 액세스할 수 없습니다. 플레이어를 닫고 다시 시도를 선택하세요."
LangString ThumbnailInstallFailed ${LANG_KOREAN} "파일 탐색기 미리 보기 그림을 설치할 수 없습니다. 다시 시도하거나 이 구성 요소를 제외하세요."
LangString OpenPlayerFinishLaunch ${LANG_KOREAN} "지금 OpenPlayer 실행"
LangString OpenPlayerFinishDefault ${LANG_KOREAN} "Windows 설정에서 기본 앱 선택"
LangString OpenPlayerComponent ${LANG_KOREAN} "미디어 브라우저가 내장된 OpenPlayer입니다."
LangString OpenPlayerThumbnails ${LANG_KOREAN} "파일 탐색기 미리 보기 그림"
LangString OpenPlayerThumbnailsMissing ${LANG_KOREAN} "파일 탐색기 미리 보기 그림(Media Feature Pack 필요)"
LangString OpenPlayerThumbnailsDescription ${LANG_KOREAN} "Windows 코덱으로 MP4, M4V, MOV, MKV, WebM 파일에서 선명한 프레임을 선택합니다. 다른 공급자와 기본 앱은 그대로 유지합니다."
LangString OpenPlayerUpdateTitle ${LANG_KOREAN} "OpenPlayer 업데이트"
LangString OpenPlayerUpdateText ${LANG_KOREAN} "OpenPlayer ${PRODUCT_VERSION} 설치를 계속합니다. 실행 중인 플레이어가 종료되며 설정, 재생 기록, 즐겨찾기는 유지됩니다."
LangString OpenPlayerUpdateNotInstalled ${LANG_KOREAN} "설치된 OpenPlayer를 찾을 수 없습니다."
LangString OpenPlayerSetupRunning ${LANG_KOREAN} "다른 OpenPlayer 설치 창을 닫고 다시 시도하세요."
!ifdef LITE_UPDATE
LangString OpenPlayerLiteOnly ${LANG_KOREAN} "이 파일은 앱 내 업데이트 전용입니다. 수동 설치에는 전체 설치 파일을 다운로드하세요."
!else
LangString OpenPlayerMpvError ${LANG_KOREAN} "libmpv 압축 해제 또는 검증에 실패했습니다. 디스크 여유 공간을 확인하고 다시 시도하세요."
!endif

; Spanish
LangString McpUnavailable ${LANG_SPANISH} "No se pudo actualizar el puente MCP de OpenPlayer. Desconecta el cliente y vuelve a intentarlo."
LangString PluginPackageType ${LANG_SPANISH} "Paquete de complementos de OpenPlayer"
LangString PluginPreviewInstall ${LANG_SPANISH} "Vista previa e instalación con OpenPlayer"
LangString PluginPreviewFailure ${LANG_SPANISH} "No se pudo instalar la vista previa. Cierra el panel de vista previa del Explorador y vuelve a intentarlo."
LangString OpenPlayerFilesUnavailable ${LANG_SPANISH} "Windows no pudo acceder a los archivos de OpenPlayer. Cierra el reproductor y selecciona Reintentar."
LangString ThumbnailInstallFailed ${LANG_SPANISH} "No se pudo instalar el proveedor de miniaturas. Inténtalo de nuevo o desmarca este componente."
LangString OpenPlayerFinishLaunch ${LANG_SPANISH} "Abrir OpenPlayer ahora"
LangString OpenPlayerFinishDefault ${LANG_SPANISH} "Elegir aplicaciones predeterminadas en Windows"
LangString OpenPlayerComponent ${LANG_SPANISH} "OpenPlayer con explorador multimedia integrado."
LangString OpenPlayerThumbnails ${LANG_SPANISH} "Miniaturas en el Explorador de archivos"
LangString OpenPlayerThumbnailsMissing ${LANG_SPANISH} "Miniaturas en el Explorador (requiere Media Feature Pack)"
LangString OpenPlayerThumbnailsDescription ${LANG_SPANISH} "Elige fotogramas nítidos en MP4, M4V, MOV, MKV y WebM con los códecs de Windows. Conserva los demás proveedores y las aplicaciones predeterminadas."
LangString OpenPlayerUpdateTitle ${LANG_SPANISH} "Actualizar OpenPlayer"
LangString OpenPlayerUpdateText ${LANG_SPANISH} "Continúa para instalar OpenPlayer ${PRODUCT_VERSION}. Se cerrará el reproductor y se conservarán los ajustes, el historial y los favoritos."
LangString OpenPlayerUpdateNotInstalled ${LANG_SPANISH} "No se encontró la instalación actual de OpenPlayer."
LangString OpenPlayerSetupRunning ${LANG_SPANISH} "Cierra la otra ventana de instalación de OpenPlayer y vuelve a intentarlo."
!ifdef LITE_UPDATE
LangString OpenPlayerLiteOnly ${LANG_SPANISH} "Este archivo solo permite actualizar desde la aplicación. Para instalar manualmente, descarga el instalador completo de OpenPlayer."
!else
LangString OpenPlayerMpvError ${LANG_SPANISH} "No se pudo extraer o verificar libmpv. Comprueba el espacio disponible y vuelve a intentarlo."
!endif

; PortugueseBR
LangString McpUnavailable ${LANG_PORTUGUESEBR} "Não foi possível atualizar a ponte MCP do OpenPlayer. Desconecte o cliente e tente novamente."
LangString PluginPackageType ${LANG_PORTUGUESEBR} "Pacote de plugin do OpenPlayer"
LangString PluginPreviewInstall ${LANG_PORTUGUESEBR} "Visualizar e instalar com o OpenPlayer"
LangString PluginPreviewFailure ${LANG_PORTUGUESEBR} "Falha ao instalar a visualização. Feche o painel de visualização do Explorador e tente novamente."
LangString OpenPlayerFilesUnavailable ${LANG_PORTUGUESEBR} "O Windows não conseguiu acessar os arquivos do OpenPlayer. Feche o reprodutor e clique em Repetir."
LangString ThumbnailInstallFailed ${LANG_PORTUGUESEBR} "Falha ao instalar o provedor de miniaturas. Tente novamente ou desmarque este componente."
LangString OpenPlayerFinishLaunch ${LANG_PORTUGUESEBR} "Abrir o OpenPlayer agora"
LangString OpenPlayerFinishDefault ${LANG_PORTUGUESEBR} "Escolher os aplicativos padrão no Windows"
LangString OpenPlayerComponent ${LANG_PORTUGUESEBR} "OpenPlayer com navegador de mídia integrado."
LangString OpenPlayerThumbnails ${LANG_PORTUGUESEBR} "Miniaturas do Explorador de Arquivos"
LangString OpenPlayerThumbnailsMissing ${LANG_PORTUGUESEBR} "Miniaturas do Explorador (requer Media Feature Pack)"
LangString OpenPlayerThumbnailsDescription ${LANG_PORTUGUESEBR} "Usa os codecs do Windows para escolher quadros nítidos em MP4, M4V, MOV, MKV e WebM. Preserva outros provedores e os aplicativos padrão."
LangString OpenPlayerUpdateTitle ${LANG_PORTUGUESEBR} "Atualizar o OpenPlayer"
LangString OpenPlayerUpdateText ${LANG_PORTUGUESEBR} "Continue para instalar o OpenPlayer ${PRODUCT_VERSION}. O reprodutor será fechado. Suas configurações, seu histórico e seus favoritos serão mantidos."
LangString OpenPlayerUpdateNotInstalled ${LANG_PORTUGUESEBR} "A instalação atual do OpenPlayer não foi encontrada."
LangString OpenPlayerSetupRunning ${LANG_PORTUGUESEBR} "Feche a outra janela de instalação do OpenPlayer e tente novamente."
!ifdef LITE_UPDATE
LangString OpenPlayerLiteOnly ${LANG_PORTUGUESEBR} "Este arquivo serve apenas para atualizações pelo aplicativo. Para instalar manualmente, baixe o instalador completo do OpenPlayer."
!else
LangString OpenPlayerMpvError ${LANG_PORTUGUESEBR} "Falha ao extrair ou verificar a libmpv. Confira o espaço disponível e tente novamente."
!endif

; French
LangString McpUnavailable ${LANG_FRENCH} "Impossible de mettre à jour le pont MCP d’OpenPlayer. Déconnectez le client et réessayez."
LangString PluginPackageType ${LANG_FRENCH} "Paquet d’extension OpenPlayer"
LangString PluginPreviewInstall ${LANG_FRENCH} "Prévisualiser et installer avec OpenPlayer"
LangString PluginPreviewFailure ${LANG_FRENCH} "Impossible d’installer le module d’aperçu. Fermez le volet de visualisation de l’Explorateur et réessayez."
LangString OpenPlayerFilesUnavailable ${LANG_FRENCH} "Windows ne peut pas accéder aux fichiers d’OpenPlayer. Fermez le lecteur et sélectionnez Réessayer."
LangString ThumbnailInstallFailed ${LANG_FRENCH} "Impossible d’installer le fournisseur de miniatures. Réessayez ou décochez ce composant."
LangString OpenPlayerFinishLaunch ${LANG_FRENCH} "Lancer OpenPlayer maintenant"
LangString OpenPlayerFinishDefault ${LANG_FRENCH} "Choisir les applications par défaut dans Windows"
LangString OpenPlayerComponent ${LANG_FRENCH} "OpenPlayer avec navigateur multimédia intégré."
LangString OpenPlayerThumbnails ${LANG_FRENCH} "Miniatures dans l’Explorateur de fichiers"
LangString OpenPlayerThumbnailsMissing ${LANG_FRENCH} "Miniatures dans l’Explorateur (Media Feature Pack requis)"
LangString OpenPlayerThumbnailsDescription ${LANG_FRENCH} "Sélectionne une image nette pour les fichiers MP4, M4V, MOV, MKV et WebM avec les codecs Windows. Les autres fournisseurs et les applications par défaut sont conservés."
LangString OpenPlayerUpdateTitle ${LANG_FRENCH} "Mettre à jour OpenPlayer"
LangString OpenPlayerUpdateText ${LANG_FRENCH} "Poursuivez pour installer OpenPlayer ${PRODUCT_VERSION}. Le lecteur sera fermé. Vos réglages, votre historique et vos favoris seront conservés."
LangString OpenPlayerUpdateNotInstalled ${LANG_FRENCH} "L’installation existante d’OpenPlayer est introuvable."
LangString OpenPlayerSetupRunning ${LANG_FRENCH} "Fermez l’autre fenêtre d’installation d’OpenPlayer et réessayez."
!ifdef LITE_UPDATE
LangString OpenPlayerLiteOnly ${LANG_FRENCH} "Ce fichier est réservé aux mises à jour depuis l’application. Pour une installation manuelle, téléchargez le programme d’installation complet."
!else
LangString OpenPlayerMpvError ${LANG_FRENCH} "Impossible d’extraire ou de vérifier libmpv. Vérifiez l’espace disponible et réessayez."
!endif

; German
LangString McpUnavailable ${LANG_GERMAN} "Die OpenPlayer-MCP-Brücke konnte nicht aktualisiert werden. Trennen Sie die Clientverbindung und versuchen Sie es erneut."
LangString PluginPackageType ${LANG_GERMAN} "OpenPlayer-Pluginpaket"
LangString PluginPreviewInstall ${LANG_GERMAN} "Mit OpenPlayer anzeigen und installieren"
LangString PluginPreviewFailure ${LANG_GERMAN} "Die Paketvorschau konnte nicht installiert werden. Schließen Sie den Vorschaubereich im Explorer und versuchen Sie es erneut."
LangString OpenPlayerFilesUnavailable ${LANG_GERMAN} "Windows kann nicht auf die OpenPlayer-Dateien zugreifen. Schließen Sie den Player und wählen Sie „Wiederholen“."
LangString ThumbnailInstallFailed ${LANG_GERMAN} "Die Miniaturansichten konnten nicht installiert werden. Versuchen Sie es erneut oder wählen Sie diese Komponente ab."
LangString OpenPlayerFinishLaunch ${LANG_GERMAN} "OpenPlayer jetzt starten"
LangString OpenPlayerFinishDefault ${LANG_GERMAN} "Standard-Apps in Windows auswählen"
LangString OpenPlayerComponent ${LANG_GERMAN} "OpenPlayer mit integriertem Medienbrowser."
LangString OpenPlayerThumbnails ${LANG_GERMAN} "Miniaturansichten im Explorer"
LangString OpenPlayerThumbnailsMissing ${LANG_GERMAN} "Miniaturansichten im Explorer (Media Feature Pack erforderlich)"
LangString OpenPlayerThumbnailsDescription ${LANG_GERMAN} "Wählt mit Windows-Codecs ein scharfes Bild für MP4, M4V, MOV, MKV und WebM aus. Andere Anbieter und Standard-Apps bleiben erhalten."
LangString OpenPlayerUpdateTitle ${LANG_GERMAN} "OpenPlayer aktualisieren"
LangString OpenPlayerUpdateText ${LANG_GERMAN} "Fahren Sie fort, um OpenPlayer ${PRODUCT_VERSION} zu installieren. Der Player wird geschlossen. Einstellungen, Verlauf und Favoriten bleiben erhalten."
LangString OpenPlayerUpdateNotInstalled ${LANG_GERMAN} "Die vorhandene OpenPlayer-Installation wurde nicht gefunden."
LangString OpenPlayerSetupRunning ${LANG_GERMAN} "Schließen Sie das andere OpenPlayer-Setupfenster und versuchen Sie es erneut."
!ifdef LITE_UPDATE
LangString OpenPlayerLiteOnly ${LANG_GERMAN} "Diese Datei ist nur für Updates innerhalb der App vorgesehen. Laden Sie zur manuellen Installation das vollständige Installationsprogramm herunter."
!else
LangString OpenPlayerMpvError ${LANG_GERMAN} "libmpv konnte nicht entpackt oder überprüft werden. Prüfen Sie den freien Speicherplatz und versuchen Sie es erneut."
!endif
