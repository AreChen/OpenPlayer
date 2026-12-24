//! Native media components with synthetic titles. Artwork IDs are host grants,
//! so this fixture deliberately exercises the host's missing-artwork state.
use super::{C, Gallery, Tr, ViewResponse, Widget, action};
use openplayer_plugin_sdk::{ActionChoice, NativePage, PageItem, PageLayout, PosterDensity};

pub(super) const TITLES: [(&str, &str); 16] = [
    ("Night Train", "夜行列车"),
    ("The Last Lighthouse", "最后的灯塔"),
    ("High Tide", "潮起时"),
    ("Winter Garden", "冬日花园"),
    ("Above the City", "城市上空"),
    ("The Glass River", "玻璃河"),
    ("Southbound", "一路向南"),
    ("After the Rain", "雨后"),
    ("The Blue Hour", "蓝色时刻"),
    ("Mountain Echoes", "山谷回声"),
    ("Postcards from Spring", "春日来信"),
    ("A Summer at Sea", "海上之夏"),
    ("Night Market", "夜市"),
    ("Silent Harbour", "静港"),
    ("Distant Hills", "远山"),
    ("The Last Train Home", "回家的末班车"),
];

fn item(tr: Tr, group: &str, i: usize) -> PageItem {
    let (en, zh) = TITLES[i];
    PageItem {
        id: format!("{group}-{i}"),
        title: tr(en, zh).into(),
        detail: format!("{}  ·  {} {}", 2026 - i % 6, 72 + i * 3, tr("min", "分钟")),
        image: None,
        page: Some(format!("open-{i}")),
        play: Some(format!("play-{i}")),
        badge: match i % 4 {
            0 => "4K",
            1 => "HDR",
            2 => tr("New", "新片"),
            _ => "",
        }
        .into(),
        progress: [36, 72, 0, 100, 14, 0][i % 6],
    }
}

pub(super) fn shelves(out: &mut ViewResponse, tr: Tr) {
    out.label(tr(
        "Click for details or double-click to simulate playback.",
        "单击查看详情，双击模拟播放。示例使用默认封面。",
    ));
    for (id, title, landscape) in [
        ("wide", tr("Landscape · 16∶9", "横向卡片 · 16∶9"), true),
        ("posters", tr("Posters · 2∶3", "海报卡片 · 2∶3"), false),
    ] {
        out.components.push(C::Shelf {
            id: id.into(),
            title: title.into(),
            landscape,
            items: (0..TITLES.len()).map(|i| item(tr, id, i)).collect(),
        });
    }
    out.components.push(C::Spotlight {
        item: item(tr, "feature", 0),
        summary: tr(
            "On the last night train, a photographer discovers a roll of film from the future.",
            "末班夜车上，一位摄影师在座位下发现了一卷来自未来的胶片。",
        )
        .into(),
        action: tr("Simulate playback", "模拟播放").into(),
    });
}

impl Gallery {
    fn segments(&self, out: &mut ViewResponse, id: &str, title: &str, labels: &[&str]) -> usize {
        let index = self
            .fields
            .get(id)
            .and_then(|v| v.parse().ok())
            .filter(|&i| i < labels.len())
            .unwrap_or(0);
        self.control(
            out,
            id,
            title,
            Widget::SegmentedControl {
                index,
                options: labels.iter().map(|&label| label.into()).collect(),
            },
        );
        index
    }

    pub(super) fn layouts(&self, out: &mut ViewResponse, tr: Tr) {
        let titles = [
            tr("Posters", "海报"),
            tr("Wide", "横版"),
            tr("Grid", "网格"),
            tr("List", "列表"),
        ];
        let mode = self.segments(out, "mode", tr("Layout", "布局"), &titles);
        let layout = match mode {
            3 => PageLayout::List {},
            2 => PageLayout::Grid { columns: 4 },
            _ => {
                let density = match self.segments(
                    out,
                    "density",
                    tr("Density", "密度"),
                    &[
                        tr("Standard", "标准"),
                        tr("Compact", "紧凑"),
                        tr("Roomy", "宽松"),
                    ],
                ) {
                    1 => PosterDensity::Compact,
                    2 => PosterDensity::Comfortable,
                    _ => PosterDensity::Standard,
                };
                if mode == 0 {
                    PageLayout::Posters { density }
                } else {
                    PageLayout::Landscape { density }
                }
            }
        };
        let id = format!("layout-{mode}");
        out.components.push(C::FormScope { id: id.clone() });
        out.components.push(C::Page {
            page: NativePage {
                page: id,
                title: titles[mode].into(),
                layout,
                offset: 0,
                total: TITLES.len() as u32,
                items: (0..TITLES.len()).map(|i| item(tr, "tile", i)).collect(),
            },
        });
    }
}

pub(super) fn results(out: &mut ViewResponse, tr: Tr, query: &str) {
    let needle = query.to_lowercase();
    let before = out.components.len();
    out.components.extend(
        TITLES
            .iter()
            .enumerate()
            .filter(|(_, (en, zh))| en.to_lowercase().contains(&needle) || zh.contains(&needle))
            .map(|(i, &(en, zh))| C::Row {
                id: format!("open-{i}"),
                label: tr(en, zh).into(),
                detail: tr("Details", "查看详情").into(),
            }),
    );
    if out.components.len() == before {
        out.label(tr("No matching sample titles", "未找到匹配的示例影片"));
    }
}

pub(super) fn detail(out: &mut ViewResponse, tr: Tr, i: usize, preview: bool) {
    let film = item(tr, "detail", i);
    out.components.push(C::FormScope {
        id: format!("detail-{i}-{}", usize::from(preview)),
    });
    out.components.push(C::Tabs {
        items: vec![
            ("info".into(), tr("Details", "影片详情").into()),
            (
                "preview".into(),
                tr("Simulated playback", "模拟播放").into(),
            ),
        ],
        active: usize::from(preview),
    });
    out.components.push(C::TextBlock {
        id: "summary".into(),
        text: format!("{}\n{}", film.title, film.detail),
    });
    if preview {
        out.label(tr(
            "Playback action received. The player is unchanged.",
            "已收到播放请求，仅在展厅内演示。",
        ));
    } else {
        out.button(
            &format!("play-{i}"),
            tr("Simulate playback", "模拟播放"),
            true,
        );
    }
    out.components.push(C::Choices {
        title: tr("More samples", "其他示例").into(),
        description: tr(
            "Select a card to see its details.",
            "选择卡片切换影片详情。",
        )
        .into(),
        items: [
            ((i + 1) % TITLES.len(), "frames"),
            ((i + 2) % TITLES.len(), "tv"),
        ]
        .into_iter()
        .map(|(index, icon)| {
            let next = item(tr, "open", index);
            ActionChoice {
                id: next.id,
                title: next.title,
                description: next.detail,
                icon: icon.into(),
            }
        })
        .collect(),
    });
    out.components.push(C::ActionBar {
        items: vec![action("back", tr("Back", "返回"))],
    });
}
