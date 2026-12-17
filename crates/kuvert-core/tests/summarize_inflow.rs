//! summarize-inflow.qnt の `run` 1 本 = この単体テスト 1 本（同じ名前を snake_case にした）。
//!
//! 仕様: docs/workflows/summarize-inflow.qnt（シナリオ）。集計は何も保存しない（読み込みの依存を読むだけ）。

use std::cell::Cell;

use kuvert_core::domain::queue::Source;
use kuvert_core::domain::simple_types::Percent;
use kuvert_core::domain::summarize_inflow::{
    self, DayCount, InflowSummary, LoadDailyInflow, Share, SourceCounts, SourceSummary,
    SummarizeInflowError,
};

/// 日ごとの件数（var daily）。読まれた回数を数えるだけで、集計からは書き換えられない
struct Daily {
    days: Vec<DayCount>,
    reads: Cell<usize>,
}

impl LoadDailyInflow for Daily {
    fn load_daily(&self) -> Vec<DayCount> {
        self.reads.set(self.reads.get() + 1);
        self.days.clone()
    }
}

/// dayOf: GitHub だけから来た日
fn day_of(total: u32, needs: u32, targets: u32) -> DayCount {
    DayCount {
        total,
        needs,
        targets,
        by_source: SourceCounts::default().with(Source::GitHub, total),
    }
}

fn run(days: Vec<DayCount>) -> Result<InflowSummary, SummarizeInflowError> {
    let daily = Daily {
        days: days.clone(),
        reads: Cell::new(0),
    };
    let result = summarize_inflow::run(&daily);
    // queryChangesNothing: 読むだけ
    assert_eq!(daily.days, days);
    assert_eq!(daily.reads.get(), 1);
    result
}

fn percent(p: u64) -> Share {
    Share::Percent(Percent::parse(p).unwrap())
}

/// evenDaysMedianAndShareTest
#[test]
fn even_days_median_and_share() {
    let s = run(vec![day_of(10, 2, 4), day_of(21, 3, 8)]).unwrap();
    assert_eq!(s.days, 2);
    assert_eq!(s.median_total, 16);
    assert_eq!(s.needs_share, percent(16));
    assert_eq!(s.median_targets, 6);
    assert_eq!(
        s.source(Source::GitHub),
        Some(SourceSummary {
            total: 31,
            share: percent(100)
        })
    );
    assert_eq!(
        s.source(Source::Gmail),
        Some(SourceSummary {
            total: 0,
            share: percent(0)
        })
    );
}

/// oddDaysMedianTest
#[test]
fn odd_days_median() {
    let s = run(vec![day_of(3, 0, 0), day_of(1, 0, 0), day_of(2, 0, 0)]).unwrap();
    assert_eq!(s.median_total, 2);
}

/// zeroInflowHasNoShareTest
#[test]
fn zero_inflow_has_no_share() {
    let s = run(vec![day_of(0, 0, 0)]).unwrap();
    assert_eq!(s.needs_share, Share::NoShare);
    assert_eq!(
        s.source(Source::GitHub).map(|x| x.share),
        Some(Share::NoShare)
    );
}

/// noDaysTest
#[test]
fn no_days() {
    assert_eq!(run(Vec::new()), Err(SummarizeInflowError::NoDays));
}

/// inconsistentDayTest
#[test]
fn inconsistent_day() {
    let bad = DayCount {
        total: 5,
        ..day_of(4, 1, 1)
    };
    assert_eq!(
        run(vec![day_of(4, 1, 1), bad]),
        Err(SummarizeInflowError::InconsistentDay(1))
    );
}
