#![allow(dead_code)]

use chrono::{DateTime, Utc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeartbeatStatus {
    Up,
    Down,
    Pending,
}

impl HeartbeatStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Pending => "pending",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct HeartbeatCheck {
    pub bucket: i64,
    pub observed_at: DateTime<Utc>,
    pub success: bool,
    pub pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeartbeatSlot {
    pub status: Option<HeartbeatStatus>,
    pub observed_at: Option<DateTime<Utc>>,
}

pub(crate) fn build_slots(
    anchor: Option<DateTime<Utc>>,
    interval_seconds: i64,
    slot_count: usize,
    now: DateTime<Utc>,
    checks: &[HeartbeatCheck],
) -> Vec<HeartbeatSlot> {
    let mut slots = vec![
        HeartbeatSlot {
            status: None,
            observed_at: None
        };
        slot_count
    ];
    let Some(anchor) = anchor else {
        return slots;
    };
    if interval_seconds <= 0 || slot_count == 0 {
        return slots;
    }
    let elapsed = (now - anchor).num_seconds().max(0);
    let tail = usize::try_from(elapsed / interval_seconds)
        .unwrap_or(usize::MAX)
        .min(slot_count);
    for check in checks {
        let Ok(bucket) = usize::try_from(check.bucket) else {
            continue;
        };
        let Some(index) = bucket.checked_add(tail) else {
            continue;
        };
        if index >= slot_count {
            continue;
        }
        let slot = &mut slots[index];
        if slot.status.is_some() {
            continue;
        }
        let status = if check.pending {
            HeartbeatStatus::Pending
        } else if check.success {
            HeartbeatStatus::Up
        } else {
            HeartbeatStatus::Down
        };
        *slot = HeartbeatSlot {
            status: Some(status),
            observed_at: Some(check.observed_at),
        };
    }
    slots
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(seconds: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(1_700_000_000 + seconds, 0).unwrap()
    }

    fn check(
        bucket: i64,
        observed_at: DateTime<Utc>,
        success: bool,
        pending: bool,
    ) -> HeartbeatCheck {
        HeartbeatCheck {
            bucket,
            observed_at,
            success,
            pending,
        }
    }

    fn empty() -> HeartbeatSlot {
        HeartbeatSlot {
            status: None,
            observed_at: None,
        }
    }

    fn slot(status: HeartbeatStatus, observed_at: DateTime<Utc>) -> HeartbeatSlot {
        HeartbeatSlot {
            status: Some(status),
            observed_at: Some(observed_at),
        }
    }

    #[test]
    fn no_anchor_returns_all_no_data() {
        assert_eq!(build_slots(None, 60, 3, at(0), &[]), vec![empty(); 3]);
    }

    #[test]
    fn fresh_check_occupies_newest_slot() {
        let checks = [check(0, at(0), true, false)];
        assert_eq!(
            build_slots(Some(at(0)), 60, 3, at(10), &checks),
            vec![slot(HeartbeatStatus::Up, at(0)), empty(), empty()]
        );
    }

    #[test]
    fn one_elapsed_interval_is_one_no_data() {
        let checks = [check(0, at(0), true, false)];
        assert_eq!(
            build_slots(Some(at(0)), 60, 3, at(60), &checks),
            vec![empty(), slot(HeartbeatStatus::Up, at(0)), empty()]
        );
    }

    #[test]
    fn elapsed_intervals_become_tail_no_data() {
        let checks = [check(0, at(0), true, false)];
        assert_eq!(
            build_slots(Some(at(0)), 60, 4, at(120), &checks),
            vec![empty(), empty(), slot(HeartbeatStatus::Up, at(0)), empty()]
        );
    }

    #[test]
    fn now_before_anchor_does_not_add_tail() {
        let checks = [check(0, at(0), true, false)];
        assert_eq!(
            build_slots(Some(at(0)), 60, 2, at(-30), &checks),
            vec![slot(HeartbeatStatus::Up, at(0)), empty()]
        );
    }

    #[test]
    fn interior_gap_stays_no_data() {
        let checks = [
            check(0, at(0), true, false),
            check(2, at(-120), false, false),
        ];
        assert_eq!(
            build_slots(Some(at(0)), 60, 4, at(0), &checks),
            vec![
                slot(HeartbeatStatus::Up, at(0)),
                empty(),
                slot(HeartbeatStatus::Down, at(-120)),
                empty()
            ]
        );
    }

    #[test]
    fn gap_is_preserved_after_resume() {
        let checks = [
            check(0, at(0), true, false),
            check(3, at(-180), true, false),
        ];
        assert_eq!(
            build_slots(Some(at(0)), 60, 5, at(0), &checks),
            vec![
                slot(HeartbeatStatus::Up, at(0)),
                empty(),
                empty(),
                slot(HeartbeatStatus::Up, at(-180)),
                empty()
            ]
        );
    }

    #[test]
    fn latest_check_wins_inside_a_bucket() {
        let checks = [check(0, at(0), false, false), check(0, at(-5), true, false)];
        assert_eq!(
            build_slots(Some(at(0)), 60, 1, at(0), &checks),
            vec![slot(HeartbeatStatus::Down, at(0))]
        );
    }

    #[test]
    fn pending_check_occupies_slot() {
        let checks = [check(0, at(0), false, true)];
        assert_eq!(
            build_slots(Some(at(0)), 60, 1, at(0), &checks),
            vec![slot(HeartbeatStatus::Pending, at(0))]
        );
    }

    #[test]
    fn tail_equal_to_slot_count_is_all_no_data() {
        assert_eq!(
            build_slots(Some(at(0)), 60, 3, at(180), &[]),
            vec![empty(); 3]
        );
    }

    #[test]
    fn frozen_window_does_not_age() {
        let checks = [check(0, at(0), true, false)];
        assert_eq!(
            build_slots(Some(at(0)), 60, 2, at(0), &checks),
            vec![slot(HeartbeatStatus::Up, at(0)), empty()]
        );
    }

    #[test]
    fn out_of_window_buckets_are_ignored() {
        let checks = [
            check(-1, at(60), true, false),
            check(3, at(-180), true, false),
        ];
        assert_eq!(
            build_slots(Some(at(0)), 60, 3, at(0), &checks),
            vec![empty(); 3]
        );
    }
}
