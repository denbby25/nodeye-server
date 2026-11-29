use chrono::{
    DateTime, Days, LocalResult, NaiveDate, NaiveDateTime, Offset, SecondsFormat, TimeZone, Utc,
};
use chrono_tz::{GapInfo, Tz};

pub fn display(instant: DateTime<Utc>, zone: Tz) -> String {
    instant
        .with_timezone(&zone)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string()
}

pub fn local_instants(local: NaiveDateTime, zone: Tz) -> LocalResult<DateTime<Utc>> {
    zone.from_local_datetime(&local)
        .map(|instant| instant.to_utc())
}

pub fn retention_instant(local: NaiveDateTime, zone: Tz) -> Option<DateTime<Utc>> {
    local_instants(local, zone).latest().or_else(|| {
        // A skipped local time expires at the first valid instant after the clock change.
        GapInfo::new(&local, &zone)?
            .end
            .map(|instant| instant.to_utc())
    })
}

pub fn local_date(instant: DateTime<Utc>, zone: &str) -> NaiveDate {
    instant
        .with_timezone(&zone.parse().unwrap_or(Tz::UTC))
        .date_naive()
}

pub fn retention_cutoff(
    now: DateTime<Utc>,
    zone: &str,
    days: u32,
) -> Result<DateTime<Utc>, sqlx::Error> {
    let zone = zone.parse().unwrap_or(Tz::UTC);
    now.with_timezone(&zone)
        .naive_local()
        .checked_sub_days(Days::new(u64::from(days)))
        .and_then(|local| retention_instant(local, zone))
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
