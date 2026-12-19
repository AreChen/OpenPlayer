use super::*;

#[derive(Clone)]
struct Row(&'static str, u64, &'static str);

impl Entry for Row {
    fn source(&self) -> &str {
        self.0
    }
    fn added(&self) -> u64 {
        self.1
    }
    fn name(&self) -> &str {
        self.2
    }
}

#[test]
fn incremental_edits_and_bulk_updates_agree_with_a_rebuild() {
    let mut records = HashMap::new();
    let mut index = Newest::default();
    index.apply(
        &mut records,
        HashMap::from([
            ("c".into(), Some(Row("two", 4, "m"))),
            ("a".into(), Some(Row("one", 3, "m"))),
            ("b".into(), Some(Row("one", 4, "m"))),
        ]),
    );
    assert_eq!(index.ids, ["b", "c", "a"]);
    assert_eq!(index.count("one"), 2);
    index.apply(
        &mut records,
        HashMap::from([
            ("c".into(), Some(Row("one", 4, "a"))),
            ("b".into(), None),
            ("unused".into(), None),
        ]),
    );
    assert_eq!(index.ids, ["c", "a"]);
    assert_eq!(index.count("one"), 2);
    assert_eq!(index.count("two"), 0);
    for n in [100, 2, 90, 15, 1] {
        let edits = (0..n)
            .map(|i| {
                let row = (i % 5 != 0).then_some(Row("two", i % 4, "b"));
                (format!("new-{i}"), row)
            })
            .collect();
        index.apply(&mut records, edits);
        let baseline = Newest::build(&records);
        assert_eq!(index.ids, baseline.ids);
        assert_eq!(index.counts, baseline.counts);
    }
}

#[test]
fn groups_keep_source_and_rank_but_can_select_better_artwork() {
    let rows = [
        (9, Some(("a", 1))),
        (7, None),
        (3, Some(("b", 3))),
        (5, Some(("a", 2))),
    ];
    let grouped = cards(rows, |r| r);
    assert_eq!(
        grouped,
        vec![
            Card {
                position: 5,
                count: 2
            },
            Card {
                position: 7,
                count: 0
            },
            Card {
                position: 3,
                count: 1
            },
        ]
    );
}

#[test]
fn cached_window_is_bounded_and_replaced_on_filter_change_or_clear() {
    let mut pages = Pages::default();
    let row = Card {
        position: 42,
        count: 1,
    };
    let (total, first) = pages.window("a", 0, 1, || vec![row; 50]);
    assert_eq!(total, 50);
    assert_eq!(first, [row]);
    assert_eq!(pages.window("a", 49, 5, || unreachable!()).1, [row]);
    assert!(
        pages
            .window("a", usize::MAX, usize::MAX, || unreachable!())
            .1
            .is_empty()
    );
    assert!(pages.window("b", 0, 1, Vec::new).1.is_empty());
    assert_eq!(pages.window("a", 0, 1, || vec![row]).0, 1);
    pages.clear();
    assert_eq!(pages.window("a", 0, 1, Vec::new).0, 0);
}
