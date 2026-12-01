//! A phone whose clock is wrong (L101). The desk sets aside, with no word,
//! a decision or a turn dated more than ten minutes ahead of its own clock
//! (`time` of `approvals`), and refuses one that came too late: a phone
//! whose clock is off by minutes had its answers vanish. The service's own
//! clock is the witness the phone has: every answer of the account service
//! carries a `Date`, kept here as the offset of the service's clock from
//! this device's. A device that sees itself more than [`LIMIT_SECONDS`] off
//! says so before it signs, instead of signing what the desk would set
//! aside.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use crate::domain::types::AppError;

/// How far this device's clock may be from the service's before it does
/// not sign: half what the desk tolerates, so the desk's own clock may
/// differ too (`mirror::MAX_AHEAD_MINUTES`).
pub const LIMIT_SECONDS: i64 = crate::code::mirror::MAX_AHEAD_MINUTES * 60 / 2;

static SEEN: AtomicBool = AtomicBool::new(false);
static OFFSET: AtomicI64 = AtomicI64::new(0);

#[cfg(test)]
thread_local! {
    /// A test's own reading, so that it never moves another test's.
    static OFFSET_FOR_TESTS: std::cell::Cell<Option<Option<i64>>> =
        const { std::cell::Cell::new(None) };
}

/// The offset of the service's clock from this device's (seconds, positive
/// when the service is ahead), from an HTTP `Date` header read at `now`.
/// `None` when the header is not a date.
#[must_use]
pub fn offset_of(date_header: &str, now: chrono::DateTime<chrono::Utc>) -> Option<i64> {
    let served = chrono::DateTime::parse_from_rfc2822(date_header.trim()).ok()?;
    Some((served.with_timezone(&chrono::Utc) - now).num_seconds())
}

/// Keeps what the service's last answer said of the time.
pub fn note_server_date(date_header: &str, now: chrono::DateTime<chrono::Utc>) {
    if let Some(offset) = offset_of(date_header, now) {
        OFFSET.store(offset, Ordering::Relaxed);
        SEEN.store(true, Ordering::Relaxed);
    }
}

fn last_offset() -> Option<i64> {
    #[cfg(test)]
    if let Some(reading) = OFFSET_FOR_TESTS.with(std::cell::Cell::get) {
        return reading;
    }
    SEEN.load(Ordering::Relaxed)
        .then(|| OFFSET.load(Ordering::Relaxed))
}

/// The refusal of a device whose clock is off by `offset` seconds from the
/// service's, if it is by more than [`LIMIT_SECONDS`]; one that never heard
/// the service is not refused (it could not sign for anyone).
#[must_use]
pub fn refusal_for(offset: Option<i64>) -> Option<AppError> {
    let offset = offset?;
    (offset.abs() > LIMIT_SECONDS).then(|| {
        let minutes = (offset.abs() + 59) / 60;
        AppError::new(
            "code_approval_clock_off",
            crate::tr!(
                "The time on this device is about {minutes} minutes off, so your Mac would set your answer aside. Set its clock to automatic, then try again.",
                minutes = minutes
            ),
        )
    })
}

/// [`refusal_for`] this device's last reading of the service's clock.
pub fn guard() -> Result<(), AppError> {
    match refusal_for(last_offset()) {
        Some(refused) => Err(refused),
        None => Ok(()),
    }
}

/// A test's reading of the service's clock, for the current thread.
#[cfg(test)]
pub(crate) fn set_for_tests(offset: Option<Option<i64>>) {
    OFFSET_FOR_TESTS.with(|cell| cell.set(offset));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_is_read_from_the_services_date() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-01T10:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        assert_eq!(offset_of("Tue, 01 Dec 2026 10:00:00 GMT", now), Some(0));
        // The service is twenty minutes ahead: this device is behind.
        assert_eq!(offset_of("Tue, 01 Dec 2026 10:20:00 GMT", now), Some(1200));
        assert_eq!(offset_of("Tue, 01 Dec 2026 09:30:00 GMT", now), Some(-1800));
        assert_eq!(offset_of("not a date", now), None);
        assert_eq!(offset_of("", now), None);
    }

    #[test]
    fn a_device_off_by_more_than_the_limit_is_refused_either_way() {
        assert!(refusal_for(None).is_none(), "never heard the service");
        assert!(refusal_for(Some(0)).is_none());
        assert!(refusal_for(Some(LIMIT_SECONDS)).is_none());
        assert!(refusal_for(Some(-LIMIT_SECONDS)).is_none());
        for off in [LIMIT_SECONDS + 1, -(LIMIT_SECONDS + 1), 3 * 3600, -86_400] {
            let refused = refusal_for(Some(off)).expect("refused");
            assert_eq!(refused.code, "code_approval_clock_off");
            assert!(
                refused.message.contains("minutes off"),
                "{}",
                refused.message
            );
        }
        // Minutes, rounded up: 7 minutes for 6 minutes 1 second.
        let refused = refusal_for(Some(-(6 * 60 + 1))).unwrap();
        assert!(
            refused.message.contains("about 7 minutes"),
            "{}",
            refused.message
        );
    }
}
