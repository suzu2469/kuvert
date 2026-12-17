//! The 流入 page numbers, computed from the sample's 28 days.

use crate::model::{Daily, SourceId};
use crate::time::md;

pub struct SourceShare {
    pub source: SourceId,
    /// Mean per day, one decimal (`11.4`).
    pub per_day: String,
    pub total: u32,
    pub pct: u32,
}

pub struct Metrics {
    /// `11/18 – 12/15 · 28 日`
    pub range: String,
    pub days: usize,
    pub inflow_median: u32,
    pub needs_pct: u32,
    pub needs_median: u32,
    pub targets_median: u32,
    pub baseline_inbox_zero_min: u32,
    /// Per day: `(date label, total, total / max, needs / total)`.
    pub bars: Vec<(String, u32, f32, f32)>,
    pub max: u32,
    /// Axis labels under days 0, 7, 14, 21 and 27.
    pub axis: Vec<String>,
    pub per_source: Vec<SourceShare>,
}

/// JS `median`: the middle, or the rounded mean of the two middles.
fn median(xs: impl Iterator<Item = u32>) -> u32 {
    let mut s: Vec<u32> = xs.collect();
    if s.is_empty() {
        return 0;
    }
    s.sort_unstable();
    let m = s.len() / 2;
    if s.len() % 2 == 1 {
        s[m]
    } else {
        ((f64::from(s[m - 1]) + f64::from(s[m])) / 2.0).round() as u32
    }
}

fn pct(part: u32, whole: u32) -> u32 {
    if whole == 0 {
        0
    } else {
        (f64::from(part) / f64::from(whole) * 100.0).round() as u32
    }
}

impl Metrics {
    pub fn from_daily(d: &[Daily], baseline_inbox_zero_min: u32) -> Metrics {
        let total: u32 = d.iter().map(|x| x.total).sum();
        let needs: u32 = d.iter().map(|x| x.needs).sum();
        let max = d.iter().map(|x| x.total).max().unwrap_or(0).max(1);
        let range = match (d.first(), d.last()) {
            (Some(a), Some(b)) => format!("{} – {} · {} 日", md(a.date), md(b.date), d.len()),
            _ => String::new(),
        };
        let per_source = SourceId::ALL
            .iter()
            .map(|&s| {
                let t: u32 = d.iter().map(|x| x.by_source[s.order()]).sum();
                SourceShare {
                    source: s,
                    per_day: format!("{:.1}", f64::from(t) / d.len().max(1) as f64),
                    total: t,
                    pct: pct(t, total),
                }
            })
            .collect();
        Metrics {
            range,
            days: d.len(),
            inflow_median: median(d.iter().map(|x| x.total)),
            needs_pct: pct(needs, total),
            needs_median: median(d.iter().map(|x| x.needs)),
            targets_median: median(d.iter().map(|x| x.targets)),
            baseline_inbox_zero_min,
            bars: d
                .iter()
                .map(|x| {
                    let n = if x.total == 0 {
                        0.0
                    } else {
                        x.needs as f32 / x.total as f32
                    };
                    (md(x.date), x.total, x.total as f32 / max as f32, n)
                })
                .collect(),
            max,
            axis: [0, 7, 14, 21, 27]
                .iter()
                .filter_map(|&i| d.get(i).map(|x| md(x.date)))
                .collect(),
            per_source,
        }
    }
}
