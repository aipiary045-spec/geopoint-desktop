//! Timestamps for the report and the startup log.
//!
//! Both files must name their own time — an old report next to a new one is
//! otherwise indistinguishable — and neither may pull in a date crate for it.

use std::time::{SystemTime, UNIX_EPOCH};

/// Now, as `2026-11-24 22:38:05 UTC`.
pub fn utc_now() -> String {
    utc_stamp(now_secs()).1
}

/// Seconds since the Unix epoch, or 0 when the clock is before it.
pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A Unix time as `20261124-183005` and `2026-11-24 18:30 UTC`.
///
/// The compact form names files, so two reports written in the same second
/// still sort and do not silently overwrite each other in practice; the
/// readable form is what the user and the report see.
pub fn utc_stamp(secs: u64) -> (String, String) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    (
        format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}"),
        format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02} UTC"),
    )
}

/// Days since 1970-01-01 to a proleptic Gregorian date (Howard Hinnant's
/// `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (
        if month <= 2 { year + 1 } else { year },
        month as u32,
        day as u32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_utc_time_is_right_without_a_date_crate() {
        assert_eq!(utc_stamp(0).0, "19700101-000000");
        // 1700000000 is 2023-11-14 22:13:20 UTC.
        assert_eq!(utc_stamp(1_700_000_000).0, "20231114-221320");
        assert_eq!(utc_stamp(1_700_000_000).1, "2023-11-14 22:13 UTC");
        // A leap day must not shift the day.
        assert_eq!(utc_stamp(1_709_164_800).0, "20240229-000000");
        // The end of a year rolls over instead of producing month 13.
        assert_eq!(utc_stamp(1_704_067_199).0, "20231231-235959");
    }

    #[test]
    fn the_readable_form_is_the_compact_one_spelled_out() {
        let (compact, readable) = utc_stamp(1_700_000_000);
        assert_eq!(compact, "20231114-221320");
        assert_eq!(readable, "2023-11-14 22:13 UTC");
        assert!(!utc_now().is_empty());
    }
}
