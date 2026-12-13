use chrono::{DateTime, Offset, SecondsFormat, Utc};
use chrono_tz::Tz;
pub use nodeye_monitoring::time_zone::{display, local_date};

pub use nodeye_monitoring::time_zone::local_instants;

pub fn retention_cutoff(
    now: DateTime<Utc>,
    zone: &str,
    days: u32,
) -> Result<DateTime<Utc>, sqlx::Error> {
    nodeye_monitoring::time_zone::retention_cutoff(now, zone, days)
        .ok_or_else(|| sqlx::Error::Protocol("Invalid retention cutoff".into()))
}

pub fn sqlite_instant(instant: DateTime<Utc>) -> String {
    instant.to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Finds where the clock turned back between two occurrences of one local time.
pub fn backward_transition(first: DateTime<Utc>, last: DateTime<Utc>, zone: Tz) -> DateTime<Utc> {
    let offset = first.with_timezone(&zone).offset().fix();
    let (mut left, mut right) = (first.timestamp(), last.timestamp());
    while right - left > 1 {
        let mid = left + (right - left) / 2;
        let instant = DateTime::from_timestamp(mid, 0).expect("timestamp between valid instants");
        if instant.with_timezone(&zone).offset().fix() == offset {
            left = mid;
        } else {
            right = mid;
        }
    }
    DateTime::from_timestamp(right, 0).expect("timestamp between valid instants")
}
