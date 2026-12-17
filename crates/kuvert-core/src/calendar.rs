//! 依存の実装: スヌーズの時刻を求める暦（Asia/Tokyo）。
//!
//! 文書: docs/workflows/snooze-item.md（ResolveSnoozeTime、合意 6）

use crate::domain::queue::SnoozeOption;
use crate::domain::simple_types::Timestamp;
use crate::domain::snooze_item::ResolveSnoozeTime;
use crate::time::{day_index, weekday};

const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;
const JST: u64 = 9 * HOUR;

/// 日本時間の暦
#[derive(Clone, Copy, Debug, Default)]
pub struct JstCalendar;

/// その日（日本時間）の 0:00
fn start_of_day(now: Timestamp) -> u64 {
    u64::try_from(day_index(now.millis()))
        .unwrap_or(0)
        .saturating_mul(DAY)
        .saturating_sub(JST)
}

impl JstCalendar {
    /// 今日の 20:00（日本時間）
    fn tonight(now: Timestamp) -> Timestamp {
        Timestamp::from_millis(start_of_day(now) + 20 * HOUR)
    }

    /// 選べるスヌーズの選択肢。20:00 を過ぎたら「今夜」を外す（合意 6）
    pub fn offered(&self, now: Timestamp) -> Vec<SnoozeOption> {
        SnoozeOption::ALL
            .into_iter()
            .filter(|option| match option {
                SnoozeOption::Tonight => now < JstCalendar::tonight(now),
                SnoozeOption::InOneHour
                | SnoozeOption::TomorrowMorning
                | SnoozeOption::NextWeek => true,
            })
            .collect()
    }
}

impl ResolveSnoozeTime for JstCalendar {
    /// 1 時間後 / 今日の 20:00 / 明日の 9:00 / 次の月曜の 9:00。答えはいつも現在時刻より後
    /// （「今夜」は 20:00 を過ぎたら出さないが、来たら翌日の 20:00 と答える）
    fn resolve(&self, option: SnoozeOption, now: Timestamp) -> Timestamp {
        let morning = |days: u64| Timestamp::from_millis(start_of_day(now) + days * DAY + 9 * HOUR);
        match option {
            SnoozeOption::InOneHour => now.plus_millis(HOUR),
            SnoozeOption::Tonight => {
                let tonight = JstCalendar::tonight(now);
                if now < tonight {
                    tonight
                } else {
                    tonight.plus_millis(DAY)
                }
            }
            SnoozeOption::TomorrowMorning => morning(1),
            SnoozeOption::NextWeek => {
                let to_monday = match (8 - weekday(now.millis())) % 7 {
                    0 => 7,
                    n => n,
                };
                morning(u64::from(to_monday))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time::{hm, md, parse_iso};

    fn at(s: &str) -> Timestamp {
        Timestamp::from_millis(parse_iso(s).unwrap_or(0))
    }

    #[test]
    fn resolves_in_tokyo_time() {
        let now = at("2026-12-15T15:00:00+09:00"); // Tuesday
        let cal = JstCalendar;
        let show = |o| {
            let t = cal.resolve(o, now).millis();
            format!("{} {}", md(t), hm(t))
        };
        assert_eq!(show(SnoozeOption::InOneHour), "12/15 16:00");
        assert_eq!(show(SnoozeOption::Tonight), "12/15 20:00");
        assert_eq!(show(SnoozeOption::TomorrowMorning), "12/16 9:00");
        assert_eq!(show(SnoozeOption::NextWeek), "12/21 9:00");
        assert_eq!(cal.offered(now).len(), 4);
    }

    #[test]
    fn tonight_is_not_offered_after_eight() {
        let cal = JstCalendar;
        let late = at("2026-12-15T20:00:00+09:00");
        assert!(!cal.offered(late).contains(&SnoozeOption::Tonight));
        assert!(
            cal.offered(at("2026-12-15T19:59:00+09:00"))
                .contains(&SnoozeOption::Tonight)
        );
        assert!(cal.resolve(SnoozeOption::Tonight, late) > late);
    }
}
