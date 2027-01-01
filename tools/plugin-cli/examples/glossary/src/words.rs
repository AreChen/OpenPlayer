use super::IndexDocument;

// Order matches ViewRequest::language_index.
pub const SEARCH: [&str; 9] = [
    "Search terms",
    "检索词条",
    "搜尋詞條",
    "用語を検索",
    "용어 검색",
    "Buscar términos",
    "Pesquisar termos",
    "Rechercher un terme",
    "Begriff suchen",
];
pub const ADD: [&str; 9] = [
    "Add sample terms",
    "添加示例词条",
    "加入範例詞條",
    "サンプル用語を追加",
    "예제 용어 추가",
    "Añadir ejemplos",
    "Adicionar exemplos",
    "Ajouter des exemples",
    "Beispielbegriffe hinzufügen",
];
pub const ERASE: [&str; 9] = [
    "Remove samples",
    "移除示例词条",
    "移除範例詞條",
    "サンプルを削除",
    "예제 삭제",
    "Eliminar ejemplos",
    "Remover exemplos",
    "Supprimer les exemples",
    "Beispiele löschen",
];
pub const CONFIRM: [&str; 9] = [
    "Remove the sample terms from this glossary?",
    "从此词汇表中移除示例词条？",
    "從此詞彙表移除範例詞條？",
    "用語集からサンプルを削除しますか？",
    "이 용어집에서 예제를 삭제할까요?",
    "¿Eliminar los ejemplos del glosario?",
    "Remover os exemplos deste glossário?",
    "Supprimer les exemples du glossaire ?",
    "Beispiele aus diesem Glossar löschen?",
];
pub const NEXT: [&str; 9] = [
    "Next page",
    "下一页",
    "下一頁",
    "次のページ",
    "다음 페이지",
    "Página siguiente",
    "Próxima página",
    "Page suivante",
    "Nächste Seite",
];
pub const SHORTER: [&str; 9] = [
    "Enter a shorter search.",
    "请缩短搜索词。",
    "請縮短搜尋詞。",
    "検索語を短くしてください。",
    "검색어를 줄여 주세요.",
    "Acorta la búsqueda.",
    "Digite um termo mais curto.",
    "Raccourcissez la recherche.",
    "Bitte kürzer suchen.",
];
pub const EMPTY: [&str; 9] = [
    "No matches. Add samples or change the search.",
    "没有匹配的词条。可以添加示例或更换搜索词。",
    "沒有符合的詞條。可加入範例或更換搜尋詞。",
    "該当なし。サンプルを追加するか、検索語を変更してください。",
    "일치하는 항목이 없습니다. 예제를 추가하거나 검색어를 바꿔 보세요.",
    "Sin resultados. Añade ejemplos o cambia la búsqueda.",
    "Nenhum resultado. Adicione exemplos ou altere a pesquisa.",
    "Aucun résultat. Ajoutez des exemples ou modifiez la recherche.",
    "Keine Treffer. Beispiele hinzufügen oder Suche ändern.",
];
pub const RESTART: [&str; 9] = [
    "Glossary changed. Search again to refresh.",
    "词汇表已更改，请重新搜索。",
    "詞彙表已變更，請重新搜尋。",
    "用語集が変更されました。もう一度検索してください。",
    "용어집이 변경되었습니다. 다시 검색하세요.",
    "Glosario actualizado. Vuelve a buscar.",
    "Glossário alterado. Pesquise novamente.",
    "Glossaire modifié. Relancez la recherche.",
    "Glossar geändert. Bitte erneut suchen.",
];
pub const CANCELLED: [&str; 9] = [
    "Cancelled",
    "已取消",
    "已取消",
    "キャンセルしました",
    "취소됨",
    "Cancelado",
    "Cancelado",
    "Annulé",
    "Abgebrochen",
];
pub const FAILED: [&str; 9] = [
    "Please try again.",
    "请重试。",
    "請再試一次。",
    "再試行してください。",
    "다시 시도하세요.",
    "Inténtalo de nuevo.",
    "Tente novamente.",
    "Réessayez.",
    "Bitte erneut versuchen.",
];

/// Sample data contains each term in all supported languages. Use a stable
/// local ID when replacing a definition, even if its title changes.
pub fn samples() -> Vec<IndexDocument> {
    [
        ("audio", "Audio", "音频 · 音訊 · 音声 · 오디오 · Audio · Áudio · Audio · Ton"),
        ("chapter", "Chapter", "章节 · 章節 · チャプター · 챕터 · Capítulo · Capítulo · Chapitre · Kapitel"),
        ("frame", "Keyframe", "关键帧 · 關鍵影格 · キーフレーム · 키 프레임 · Fotograma clave · Quadro-chave · Image clé · Schlüsselbild"),
        ("playlist", "Playlist", "播放列表 · 播放清單 · プレイリスト · 재생목록 · Lista de reproducción · Lista de reprodução · Liste de lecture · Wiedergabeliste"),
        ("subtitle", "Subtitle", "字幕 · 字幕 · 字幕 · 자막 · Subtítulo · Legenda · Sous-titre · Untertitel"),
        ("volume", "Volume", "音量 · 音量 · 音量 · 볼륨 · Volumen · Volume · Volume · Lautstärke"),
    ].into_iter().map(|(id, title, text)| IndexDocument {
        id: id.into(),
        title: title.into(),
        text: text.into(),
        tags: vec!["sample".into()],
        ..Default::default()
    }).collect()
}
