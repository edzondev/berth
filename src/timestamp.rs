use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::{
        SystemInformation::GetSystemTime,
        Time::{SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime},
    },
};

use crate::consts::{NS_PER_MS, NS_PER_TICK, TICKS_PER_MINUTE, UNIX_EPOCH_TICKS, UTC_PATTERN};

pub fn now() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn ticks(time: &SYSTEMTIME) -> Option<i128> {
    let mut file = FILETIME::default();
    // SAFETY: both pointers are valid for the call. Windows checks the calendar date.
    if unsafe { SystemTimeToFileTime(time, &mut file) } == 0 {
        return None;
    }
    Some((i128::from(file.dwHighDateTime) << 32) | i128::from(file.dwLowDateTime))
}

// Docker emits UTC RFC3339Nano with an optional fraction of up to nine digits.
pub fn parse_utc(stamp: &str) -> Option<(i64, SYSTEMTIME)> {
    let stamp = stamp
        .strip_suffix('Z')
        .or_else(|| stamp.strip_suffix("+00:00"))?;
    let (whole, fraction) = stamp.split_at_checked(UTC_PATTERN.len())?;
    for (byte, &pattern) in whole.bytes().zip(UTC_PATTERN) {
        if byte != pattern && !(pattern == b'0' && byte.is_ascii_digit()) {
            return None;
        }
    }
    let nanos = if fraction.is_empty() {
        0
    } else {
        let part = fraction.strip_prefix('.')?;
        if part.len() > 9 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<i64>().ok()? * 10_i64.pow(9 - part.len() as u32)
    };
    let field = |range: std::ops::Range<usize>| whole.get(range)?.parse::<u16>().ok();
    let utc = SYSTEMTIME {
        wYear: field(0..4)?,
        wMonth: field(5..7)?,
        wDay: field(8..10)?,
        wHour: field(11..13)?,
        wMinute: field(14..16)?,
        wSecond: field(17..19)?,
        wMilliseconds: (nanos / NS_PER_MS) as u16,
        ..Default::default()
    };
    // Preserve the sub-millisecond digits used to resume a log stream.
    let ns = (ticks(&utc)? - UNIX_EPOCH_TICKS) * NS_PER_TICK + i128::from(nanos % NS_PER_MS);
    Some((ns.try_into().ok()?, utc))
}

pub fn local_time(utc: &SYSTEMTIME) -> Option<SYSTEMTIME> {
    let mut local = SYSTEMTIME::default();
    // SAFETY: null selects the system time zone. Input and output are distinct.
    let ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), utc, &mut local) };
    (ok != 0).then_some(local)
}

pub fn clock(time: &SYSTEMTIME) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        time.wHour, time.wMinute, time.wSecond, time.wMilliseconds
    )
}

pub fn failure_time() -> String {
    let mut utc = SYSTEMTIME::default();
    // SAFETY: utc is writable for the entire call.
    unsafe { GetSystemTime(&mut utc) };
    let local = local_time(&utc).unwrap_or(utc);
    let offset = match (ticks(&local), ticks(&utc)) {
        (Some(local), Some(utc)) => (local - utc) / TICKS_PER_MINUTE,
        _ => 0,
    };
    let sign = if offset < 0 { '-' } else { '+' };
    format!(
        "{:04}-{:02}-{:02}T{}{sign}{:02}:{:02}",
        local.wYear,
        local.wMonth,
        local.wDay,
        clock(&local),
        offset.abs() / 60,
        offset.abs() % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_nanos_preserve_fraction_and_range() {
        for (stamp, expected) in [
            ("1970-01-01T00:00:00Z", 0),
            ("1970-01-01T00:00:00.000000001+00:00", 1),
            ("1969-12-31T23:59:59.999999999Z", -1),
            ("2000-02-29T23:59:59.1Z", 951_868_799_100_000_000),
            ("2026-12-13T01:02:03.004Z", 1_797_123_723_004_000_000),
            ("1677-09-21T00:12:43.145224192Z", i64::MIN),
            ("2262-04-11T23:47:16.854775807Z", i64::MAX),
        ] {
            assert_eq!(
                parse_utc(stamp).map(|(ns, _)| ns),
                Some(expected),
                "{stamp}"
            );
        }
    }

    #[test]
    fn invalid_or_out_of_range_timestamps_are_rejected() {
        for stamp in [
            "1900-02-29T00:00:00Z",
            "2026-12-13T24:00:00Z",
            "2026-12-13T01:02:03.Z",
            "2026-12-13T01:02:03.1234567890Z",
            "2026-12-13T01:02:03.+1Z",
            "2026-12-13T01:02:03",
            "2026-12-13T01:02:03-05:00",
            "2026-12-13T01:02:🚢Z",
            "1677-09-21T00:12:43.145224191Z",
            "2262-04-11T23:47:16.854775808Z",
        ] {
            assert!(parse_utc(stamp).is_none(), "{stamp}");
        }
    }
}
