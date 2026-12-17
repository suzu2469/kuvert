//! Sample-clock time: epoch milliseconds in, Japanese display strings out.
//! The UI is Japanese and the sample is in JST, so every format is JST.

const DAY: i64 = 86_400_000;
const JST: i64 = 9 * 3_600_000;

/// `2026-12-15T14:48:00+09:00` (or `...Z`) → epoch ms.
pub fn parse_iso(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
    let rest = &s[19..];
    let offset = match rest.as_bytes().first() {
        None | Some(b'Z') => 0,
        Some(&sign @ (b'+' | b'-')) => {
            let oh = rest.get(1..3)?.parse::<i64>().ok()?;
            let om = rest.get(4..6)?.parse::<i64>().ok()?;
            let o = (oh * 60 + om) * 60_000;
            if sign == b'+' { o } else { -o }
        }
        _ => return None,
    };
    let ms = days_from_civil(y, mo, d) * DAY + ((h * 60 + mi) * 60 + se) * 1000 - offset;
    u64::try_from(ms).ok()
}

/// `2026-12-15` → midnight JST of that day.
pub fn parse_date_jst(s: &str) -> Option<u64> {
    parse_iso(&format!("{s}T00:00:00+09:00"))
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Days since the epoch, counted in JST.
pub fn day_index(ms: u64) -> i64 {
    (ms as i64 + JST).div_euclid(DAY)
}

/// 0 = Sunday, in JST.
pub fn weekday(ms: u64) -> u32 {
    (day_index(ms) + 4).rem_euclid(7) as u32
}

/// `14:48`
pub fn hm(ms: u64) -> String {
    let t = (ms as i64 + JST).rem_euclid(DAY) / 60_000;
    format!("{}:{:02}", t / 60, t % 60)
}

/// `12/15`
pub fn md(ms: u64) -> String {
    let (_, m, d) = civil_from_days(day_index(ms));
    format!("{m}/{d}")
}

/// Row time: `14:48` today, `昨日`, else `12/13`.
pub fn fmt_short(at: u64, now: u64) -> String {
    match day_index(now) - day_index(at) {
        0 => hm(at),
        1 => "昨日".into(),
        _ => md(at),
    }
}

/// Property/log time: `今日 14:48`, `昨日 17:02`, `12/12 10:05`.
pub fn fmt_long(at: u64, now: u64) -> String {
    let day = match day_index(now) - day_index(at) {
        0 => "今日".to_string(),
        1 => "昨日".to_string(),
        _ => md(at),
    };
    format!("{day} {}", hm(at))
}

/// `35 分待ち`, `3 時間待ち`, `2 日待ち`.
pub fn wait_text(at: u64, now: u64) -> String {
    let m = ((now as f64 - at as f64) / 60_000.0).round().max(1.0) as u64;
    if m < 60 {
        format!("{m} 分待ち")
    } else if m < 1440 {
        format!("{} 時間待ち", m / 60)
    } else {
        format!("{} 日待ち", m / 1440)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_jst() {
        let t = parse_iso("2026-12-15T14:48:00+09:00").unwrap();
        assert_eq!(t, parse_iso("2026-12-15T05:48:00Z").unwrap());
        assert_eq!(hm(t), "14:48");
        assert_eq!(md(t), "12/15");
        assert_eq!(weekday(t), 2, "2026-12-15 is a Tuesday");
        let now = parse_iso("2026-12-15T15:00:00+09:00").unwrap();
        assert_eq!(
            wait_text(parse_iso("2026-12-15T14:25:00+09:00").unwrap(), now),
            "35 分待ち"
        );
        assert_eq!(
            fmt_short(parse_iso("2026-12-14T18:20:00+09:00").unwrap(), now),
            "昨日"
        );
        assert_eq!(
            fmt_long(parse_iso("2026-12-12T10:05:00+09:00").unwrap(), now),
            "12/12 10:05"
        );
    }
}
