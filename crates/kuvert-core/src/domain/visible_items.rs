//! 表示する項目（VisibleItems）。見てよいものを絞り込んで並べるだけの薄いクエリ（ワークフローにしない。ルール11）。
//!
//! 文書: docs/workflows/README.md（ワークフローにしないもの）

use super::queue::{Item, Source};

/// 並び順。既定は「Hermes の待ちを先に、あとは届いた順」（合意 4）。後回しにした項目は最後（合意 B9）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Sort {
    #[default]
    HermesFirst,
    Newest,
    Oldest,
    BySource,
}

impl Sort {
    pub const ALL: [Sort; 4] = [
        Sort::HermesFirst,
        Sort::Newest,
        Sort::Oldest,
        Sort::BySource,
    ];
}

/// 絞り込みと並び順
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibleItemsQuery<'a> {
    /// ソースで絞る（None = すべて）
    pub source: Option<Source>,
    /// 検索語（前後の空白は無視。大文字と小文字を区別しない）
    pub search: &'a str,
    pub sort: Sort,
}

/// 検索語を、タイトル・参照・相手・理由に含むか。通知の本文は検索しない（信頼できない入力を判断に使わない）
pub fn matches_search(item: &Item, needle: &str) -> bool {
    let n = item.notice();
    [&n.title, &n.reference, &n.who, &n.reason]
        .iter()
        .any(|field| field.to_lowercase().contains(needle))
}

/// キューの項目を絞り込んで並べる
pub fn visible_items<'a>(queue: &'a [Item], query: &VisibleItemsQuery<'_>) -> Vec<&'a Item> {
    let needle = query.search.trim().to_lowercase();
    let mut items: Vec<&Item> = queue
        .iter()
        .filter(|item| query.source.is_none_or(|s| item.source() == s))
        .filter(|item| needle.is_empty() || matches_search(item, &needle))
        .collect();
    items.sort_by(|a, b| {
        let newest = b.received_at().cmp(&a.received_at());
        let oldest = a.received_at().cmp(&b.received_at());
        match query.sort {
            // 後回しにした項目は最後に、後回しにした順（キューの順。並べ替えは安定）に並べる（合意 B9）
            Sort::HermesFirst => match (a.skipped(), b.skipped()) {
                (false, false) => {
                    let hermes = |item: &Item| item.source() != Source::Hermes;
                    hermes(a).cmp(&hermes(b)).then(oldest)
                }
                (skipped_a, skipped_b) => skipped_a.cmp(&skipped_b),
            },
            Sort::Newest => newest,
            Sort::Oldest => oldest,
            Sort::BySource => a.source().order().cmp(&b.source().order()).then(newest),
        }
    });
    items
}
