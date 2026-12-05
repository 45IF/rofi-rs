use drun_rs::port::{SearchIndex, drun_score};

#[test]
fn rank_matches_scores_in_catalog_order() {
    let rows = [
        ("Éditeur", "Editor\u{1f}Text"),
        ("Terminal", "System"),
        ("Feather", "Editor\u{1f}Text"),
        ("Editor", "Text"),
    ];
    let index = SearchIndex::new(rows);
    for query in ["", "e", "edit", "text -fea", "édi", "ÉDI", " ", "--"] {
        let mut expected: Vec<_> = rows
            .iter()
            .enumerate()
            .filter_map(|(index, (name, fields))| {
                let score = drun_score(
                    Some(query.as_bytes()),
                    Some(name.as_bytes()),
                    Some(fields.as_bytes()),
                );
                (score >= 0).then_some((score, index))
            })
            .collect();
        expected.sort_unstable();
        assert_eq!(
            index.rank(query),
            expected
                .into_iter()
                .map(|(_, index)| index)
                .collect::<Vec<_>>()
        );
    }
}
