//! 流入を集計する（SummarizeInflow）。クエリのワークフロー（何も保存しない）。
//!
//! 文書: docs/workflows/summarize-inflow.md
//! 仕様: docs/workflows/summarize-inflow.qnt（ステップ・守る性質・シナリオ）

use super::queue::{Source, percent_saturating};
use super::simple_types::Percent;

/// ソースごとの件数
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceCounts {
    github: u32,
    gmail: u32,
    slack: u32,
    linear: u32,
    claude_code: u32,
    hermes: u32,
}

impl SourceCounts {
    pub fn get(&self, source: Source) -> u32 {
        match source {
            Source::GitHub => self.github,
            Source::Gmail => self.gmail,
            Source::Slack => self.slack,
            Source::Linear => self.linear,
            Source::ClaudeCode => self.claude_code,
            Source::Hermes => self.hermes,
        }
    }

    pub fn with(self, source: Source, count: u32) -> SourceCounts {
        match source {
            Source::GitHub => SourceCounts {
                github: count,
                ..self
            },
            Source::Gmail => SourceCounts {
                gmail: count,
                ..self
            },
            Source::Slack => SourceCounts {
                slack: count,
                ..self
            },
            Source::Linear => SourceCounts {
                linear: count,
                ..self
            },
            Source::ClaudeCode => SourceCounts {
                claude_code: count,
                ..self
            },
            Source::Hermes => SourceCounts {
                hermes: count,
                ..self
            },
        }
    }

    fn sum(&self) -> u64 {
        Source::ALL.iter().map(|s| u64::from(self.get(*s))).sum()
    }
}

/// 1日の流入（DayCount）= 合計 AND 要対応 AND 対象単位に束ねた件数 AND ソースごとの件数（どれも 0 以上）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayCount {
    pub total: u32,
    pub needs: u32,
    pub targets: u32,
    pub by_source: SourceCounts,
}

/// 割合（Share）= パーセント（0〜100 の整数）OR 割合なし（分母が0）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Share {
    Percent(Percent),
    NoShare,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceSummary {
    pub total: u64,
    pub share: Share,
}

/// 流入の集計（InflowSummary）
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InflowSummary {
    pub days: usize,
    pub median_total: u32,
    pub needs_share: Share,
    pub median_needs: u32,
    pub median_targets: u32,
    per_source: Vec<(Source, SourceSummary)>,
}

impl InflowSummary {
    /// ソースごとの合計と割合（Source::ALL の順）
    pub fn per_source(&self) -> &[(Source, SourceSummary)] {
        &self.per_source
    }

    pub fn source(&self, source: Source) -> Option<SourceSummary> {
        self.per_source
            .iter()
            .find(|(s, _)| *s == source)
            .map(|(_, summary)| *summary)
    }
}

/// 失敗 = 集計する日がない OR 件数が合わない日がある（何日目か。0 から）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SummarizeInflowError {
    NoDays,
    InconsistentDay(usize),
}

/// 依存: 日ごとの件数を読む（LoadDailyInflow）
pub trait LoadDailyInflow {
    fn load_daily(&self) -> Vec<DayCount>;
}

/// 1日の件数が合っているか: ソースごとの件数の和 = 合計、要対応 ≦ 合計、束ねた件数 ≦ 合計（0 以上は型で守る）
pub fn is_consistent(day: &DayCount) -> bool {
    day.by_source.sum() == u64::from(day.total)
        && day.needs <= day.total
        && day.targets <= day.total
}

/// ステップ1: 日ごとの件数を確かめる（ValidateDays）。日がなければ NoDays、合わない日があれば最初のその日
pub fn validate_days(days: &[DayCount]) -> Result<&[DayCount], SummarizeInflowError> {
    if days.is_empty() {
        return Err(SummarizeInflowError::NoDays);
    }
    match days.iter().position(|day| !is_consistent(day)) {
        Some(first_bad) => Err(SummarizeInflowError::InconsistentDay(first_bad)),
        None => Ok(days),
    }
}

/// 中央値（Median）。偶数個なら真ん中の2つの平均を四捨五入。空なら 0
pub fn median(xs: impl Iterator<Item = u32>) -> u32 {
    let mut sorted: Vec<u32> = xs.collect();
    sorted.sort_unstable();
    let half = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted.get(half).copied().unwrap_or(0)
    } else {
        match (sorted.get(half.wrapping_sub(1)), sorted.get(half)) {
            (Some(a), Some(b)) => {
                u32::try_from((u64::from(*a) + u64::from(*b)).div_ceil(2)).unwrap_or(u32::MAX)
            }
            (None, Some(_)) | (Some(_), None) | (None, None) => 0,
        }
    }
}

/// part / total のパーセントを四捨五入（total > 0）
pub fn percent_rounded(part: u64, total: u64) -> u64 {
    (part * 200 + total) / (2 * total)
}

/// 割合を作る。分母が0なら割合なし
pub fn share_of(part: u64, total: u64) -> Share {
    if total == 0 {
        Share::NoShare
    } else {
        Share::Percent(percent_saturating(percent_rounded(part, total)))
    }
}

fn sum_of(days: &[DayCount], f: impl Fn(&DayCount) -> u32) -> u64 {
    days.iter().map(|day| u64::from(f(day))).sum()
}

/// ステップ2: 集計する（Summarize）
pub fn summarize(days: &[DayCount]) -> InflowSummary {
    let total = sum_of(days, |day| day.total);
    InflowSummary {
        days: days.len(),
        median_total: median(days.iter().map(|day| day.total)),
        needs_share: share_of(sum_of(days, |day| day.needs), total),
        median_needs: median(days.iter().map(|day| day.needs)),
        median_targets: median(days.iter().map(|day| day.targets)),
        per_source: Source::ALL
            .iter()
            .map(|s| {
                let source_total = sum_of(days, |day| day.by_source.get(*s));
                (
                    *s,
                    SourceSummary {
                        total: source_total,
                        share: share_of(source_total, total),
                    },
                )
            })
            .collect(),
    }
}

/// 流入を集計する（SummarizeInflow）: 日ごとの件数を確かめる → 集計する
pub fn summarize_inflow(days: &[DayCount]) -> Result<InflowSummary, SummarizeInflowError> {
    let valid = validate_days(days)?;
    Ok(summarize(valid))
}

/// ワークフロー（クエリ）: 読み込み → 判断（summarize_inflow）。何も保存しない
pub fn run(load: &impl LoadDailyInflow) -> Result<InflowSummary, SummarizeInflowError> {
    summarize_inflow(&load.load_daily())
}
