use std::collections::HashSet;
use std::time::Duration;

use chrono::{Datelike, NaiveDate};

/// Default sliding window count (newest 200 messages per folder).
pub const DEFAULT_SYNC_WINDOW_COUNT: u32 = 200;

/// Default load-older batch size.
pub const DEFAULT_LOAD_OLDER_BATCH: u32 = 100;

/// Backoff schedule on repeated network failures: `5s -> 15s -> 45s -> 120s -> 300s`.
const BACKOFF_STEPS_SECS: &[u64] = &[5, 15, 45, 120, 300];

/// Result of planning an initial sliding-window sync for a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitialWindowPlan {
    /// Sorted ascending UIDs to fetch (newest `window_count`).
    pub uids_to_fetch: Vec<u32>,
    /// Highest UID observed in the window (or 0 if mailbox empty).
    pub highest_uid: u32,
    /// Lowest UID in the fetched window (or `None` if mailbox empty).
    pub lowest_uid: Option<u32>,
    /// True if server has older UIDs strictly `< lowest_uid`.
    pub has_more_older: bool,
}

/// Result of planning a "Load Older" pagination fetch (`UID < lowest_uid`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadOlderPlan {
    /// Sorted ascending UIDs strictly `< current_lowest_uid` (newest `batch_size` of those).
    pub uids_to_fetch: Vec<u32>,
    /// Updated `lowest_uid` after fetching this batch.
    pub new_lowest_uid: Option<u32>,
    /// True if server still has UIDs strictly `< new_lowest_uid`.
    pub has_more_older: bool,
}

/// Result of planning an incremental sync against an already-initialized folder window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncrementalPlan {
    /// Newly arrived UIDs (`> current_highest_uid`).
    pub new_uids: Vec<u32>,
    /// Local UIDs inside the cached window that no longer exist on the server.
    pub deleted_local_uids: Vec<u32>,
    /// Local UIDs still present on the server whose flags should be reconciled.
    pub existing_window_uids: Vec<u32>,
    /// Updated `highest_uid`.
    pub new_highest_uid: u32,
    /// Updated `lowest_uid`.
    pub new_lowest_uid: Option<u32>,
    /// True if server has UIDs strictly `< new_lowest_uid`.
    pub has_more_older: bool,
}

/// Determines whether a folder's local cache MUST be reset because `UIDVALIDITY` changed.
pub fn should_reset_for_uid_validity(saved: Option<u32>, server: Option<u32>) -> bool {
    matches!((saved, server), (Some(old), Some(new)) if old != new)
}

/// Formats an RFC 3501 ASCII `SINCE <DD-Mon-YYYY>` IMAP `UID SEARCH` criteria string.
///
/// Uses fixed English month abbreviations regardless of OS locale.
pub fn format_imap_since_criteria(cutoff: NaiveDate) -> String {
    let month = match cutoff.month() {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "Jan",
    };
    format!("SINCE {:02}-{}-{:04}", cutoff.day(), month, cutoff.year())
}

/// Computes the initial sliding-window plan from all server UIDs (takes the newest `window_count`).
pub fn compute_initial_window(all_server_uids: &[u32], window_count: u32) -> InitialWindowPlan {
    compute_initial_window_with_since(all_server_uids, None, window_count)
}

/// Computes the initial sliding-window plan combining `sync_window_days` (`since_uids`) and
/// `sync_window_count`, while computing `has_more_older` against `all_server_uids` so
/// "加载更早邮件" can always reach messages older than the initial day window.
pub fn compute_initial_window_with_since(
    all_server_uids: &[u32],
    since_uids: Option<&[u32]>,
    window_count: u32,
) -> InitialWindowPlan {
    let all_sorted = sorted_unique(all_server_uids);
    if all_sorted.is_empty() {
        return InitialWindowPlan {
            uids_to_fetch: Vec::new(),
            highest_uid: 0,
            lowest_uid: None,
            has_more_older: false,
        };
    }

    let min_server_uid = all_sorted[0];
    let max_server_uid = *all_sorted.last().unwrap_or(&0);

    let candidates: Vec<u32> = match since_uids {
        Some(since) => {
            let all_set: HashSet<u32> = all_sorted.iter().copied().collect();
            sorted_unique(since)
                .into_iter()
                .filter(|u| all_set.contains(u))
                .collect()
        }
        None => all_sorted.clone(),
    };

    if candidates.is_empty() {
        // Server has messages, all older than the initial SINCE window.
        // Record highest_uid = max_server_uid so subsequent polls run incrementally
        // (only truly new arrivals > max_server_uid) while keeping has_more_older = true.
        return InitialWindowPlan {
            uids_to_fetch: Vec::new(),
            highest_uid: max_server_uid,
            lowest_uid: None,
            has_more_older: true,
        };
    }

    let limit = (window_count.max(1)) as usize;
    let start_idx = candidates.len().saturating_sub(limit);
    let uids_to_fetch = candidates[start_idx..].to_vec();
    let highest_uid = (*uids_to_fetch.last().unwrap_or(&0)).max(max_server_uid);
    let lowest_uid = uids_to_fetch.first().copied();
    let has_more_older = lowest_uid.is_some_and(|low| low > min_server_uid);

    InitialWindowPlan {
        uids_to_fetch,
        highest_uid,
        lowest_uid,
        has_more_older,
    }
}

/// Computes the next batch of older UIDs strictly `< current_lowest_uid`.
pub fn compute_load_older_window(
    all_server_uids: &[u32],
    current_lowest_uid: Option<u32>,
    batch_size: u32,
) -> LoadOlderPlan {
    let sorted = sorted_unique(all_server_uids);
    if sorted.is_empty() {
        return LoadOlderPlan {
            uids_to_fetch: Vec::new(),
            new_lowest_uid: current_lowest_uid,
            has_more_older: false,
        };
    }

    let older: Vec<u32> = match current_lowest_uid {
        Some(low) => sorted.iter().copied().filter(|&u| u < low).collect(),
        None => sorted.clone(),
    };

    if older.is_empty() {
        return LoadOlderPlan {
            uids_to_fetch: Vec::new(),
            new_lowest_uid: current_lowest_uid,
            has_more_older: false,
        };
    }

    let limit = (batch_size.max(1)) as usize;
    let start_idx = older.len().saturating_sub(limit);
    let uids_to_fetch = older[start_idx..].to_vec();
    let new_lowest_uid = uids_to_fetch.first().copied().or(current_lowest_uid);
    let min_server_uid = sorted[0];
    let has_more_older = new_lowest_uid.is_some_and(|low| low > min_server_uid);

    LoadOlderPlan {
        uids_to_fetch,
        new_lowest_uid,
        has_more_older,
    }
}

/// Computes an incremental sync plan comparing current server UIDs against cached local UIDs.
pub fn compute_incremental_plan(
    all_server_uids: &[u32],
    local_uids: &[u32],
    current_highest_uid: u32,
    current_lowest_uid: Option<u32>,
) -> IncrementalPlan {
    let sorted_server = sorted_unique(all_server_uids);
    let server_set: HashSet<u32> = sorted_server.iter().copied().collect();

    let new_uids: Vec<u32> = sorted_server
        .iter()
        .copied()
        .filter(|&u| u > current_highest_uid)
        .collect();

    let mut deleted_local_uids = Vec::new();
    let mut existing_window_uids = Vec::new();
    for &u in local_uids {
        if server_set.contains(&u) {
            existing_window_uids.push(u);
        } else {
            deleted_local_uids.push(u);
        }
    }
    existing_window_uids.sort_unstable();
    deleted_local_uids.sort_unstable();

    let new_highest_uid = new_uids
        .last()
        .copied()
        .unwrap_or(current_highest_uid)
        .max(current_highest_uid);

    let new_lowest_uid = existing_window_uids
        .first()
        .copied()
        .or_else(|| new_uids.first().copied())
        .or(current_lowest_uid);

    let has_more_older = match (new_lowest_uid, sorted_server.first().copied()) {
        (Some(low), Some(min_srv)) => low > min_srv,
        (None, Some(_)) => true,
        _ => false,
    };

    IncrementalPlan {
        new_uids,
        deleted_local_uids,
        existing_window_uids,
        new_highest_uid,
        new_lowest_uid,
        has_more_older,
    }
}

/// Returns the exponential backoff duration for a 1-based failure attempt:
/// `1 -> 5s, 2 -> 15s, 3 -> 45s, 4 -> 120s, >=5 -> 300s`.
pub fn backoff_duration(attempt: u32) -> Duration {
    let idx = attempt.saturating_sub(1) as usize;
    let secs = BACKOFF_STEPS_SECS
        .get(idx)
        .copied()
        .unwrap_or(*BACKOFF_STEPS_SECS.last().unwrap_or(&300));
    Duration::from_secs(secs)
}

fn sorted_unique(uids: &[u32]) -> Vec<u32> {
    let mut v: Vec<u32> = uids.iter().copied().filter(|&u| u > 0).collect();
    v.sort_unstable();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_window_and_load_older_cursor_math() {
        let server_uids: Vec<u32> = (1..=500).collect();

        // Initial window of 200 -> fetches 301..=500, has_more_older = true
        let init = compute_initial_window(&server_uids, 200);
        assert_eq!(init.uids_to_fetch.len(), 200);
        assert_eq!(init.uids_to_fetch[0], 301);
        assert_eq!(*init.uids_to_fetch.last().unwrap(), 500);
        assert_eq!(init.highest_uid, 500);
        assert_eq!(init.lowest_uid, Some(301));
        assert!(init.has_more_older);

        // First load_older (batch 150) -> fetches 151..=300, strictly < 301
        let older1 = compute_load_older_window(&server_uids, init.lowest_uid, 150);
        assert_eq!(older1.uids_to_fetch.len(), 150);
        assert_eq!(older1.uids_to_fetch[0], 151);
        assert_eq!(*older1.uids_to_fetch.last().unwrap(), 300);
        assert_eq!(older1.new_lowest_uid, Some(151));
        assert!(older1.has_more_older);

        // Second load_older (batch 200) -> fetches 1..=150, reaches bottom, has_more_older = false
        let older2 = compute_load_older_window(&server_uids, older1.new_lowest_uid, 200);
        assert_eq!(older2.uids_to_fetch.len(), 150);
        assert_eq!(older2.uids_to_fetch[0], 1);
        assert_eq!(*older2.uids_to_fetch.last().unwrap(), 150);
        assert_eq!(older2.new_lowest_uid, Some(1));
        assert!(!older2.has_more_older);

        // Third load_older -> empty, has_more_older = false
        let older3 = compute_load_older_window(&server_uids, older2.new_lowest_uid, 100);
        assert!(older3.uids_to_fetch.is_empty());
        assert!(!older3.has_more_older);
    }

    #[test]
    fn incremental_plan_and_uid_validity_reset() {
        assert!(!should_reset_for_uid_validity(None, Some(100)));
        assert!(!should_reset_for_uid_validity(Some(100), Some(100)));
        assert!(should_reset_for_uid_validity(Some(100), Some(101)));

        let server_uids = vec![10, 20, 30, 40, 50, 60];
        let local_uids = vec![30, 35, 40]; // 35 was deleted on server; 50, 60 are new
        let inc = compute_incremental_plan(&server_uids, &local_uids, 40, Some(30));
        assert_eq!(inc.new_uids, vec![50, 60]);
        assert_eq!(inc.deleted_local_uids, vec![35]);
        assert_eq!(inc.existing_window_uids, vec![30, 40]);
        assert_eq!(inc.new_highest_uid, 60);
        assert_eq!(inc.new_lowest_uid, Some(30));
        assert!(inc.has_more_older);
    }

    #[test]
    fn backoff_schedule_matches_spec() {
        assert_eq!(backoff_duration(1), Duration::from_secs(5));
        assert_eq!(backoff_duration(2), Duration::from_secs(15));
        assert_eq!(backoff_duration(3), Duration::from_secs(45));
        assert_eq!(backoff_duration(4), Duration::from_secs(120));
        assert_eq!(backoff_duration(5), Duration::from_secs(300));
        assert_eq!(backoff_duration(10), Duration::from_secs(300));
    }

    #[test]
    fn imap_since_criteria_uses_rfc3501_english_months() {
        let months = [
            (1, "Jan"),
            (2, "Feb"),
            (3, "Mar"),
            (4, "Apr"),
            (5, "May"),
            (6, "Jun"),
            (7, "Jul"),
            (8, "Aug"),
            (9, "Sep"),
            (10, "Oct"),
            (11, "Nov"),
            (12, "Dec"),
        ];
        for (m, abbr) in months {
            let d = NaiveDate::from_ymd_opt(2026, m, 5).unwrap();
            assert_eq!(format_imap_since_criteria(d), format!("SINCE 05-{abbr}-2026"));
        }
        let d2 = NaiveDate::from_ymd_opt(2025, 12, 31).unwrap();
        assert_eq!(format_imap_since_criteria(d2), "SINCE 31-Dec-2025");
    }

    #[test]
    fn initial_window_with_since_respects_days_and_preserves_has_more_older() {
        let all_uids: Vec<u32> = (1..=500).collect();

        // Case 1: Only newest 80 UIDs (421..=500) fall within 90 days, count limit is 200
        let since_80: Vec<u32> = (421..=500).collect();
        let plan1 = compute_initial_window_with_since(&all_uids, Some(&since_80), 200);
        assert_eq!(plan1.uids_to_fetch, since_80);
        assert_eq!(plan1.highest_uid, 500);
        assert_eq!(plan1.lowest_uid, Some(421));
        assert!(plan1.has_more_older);

        // Load older can now pull messages strictly older than the 90-day window (321..=420)
        let older1 = compute_load_older_window(&all_uids, plan1.lowest_uid, 100);
        assert_eq!(older1.uids_to_fetch.first(), Some(&321));
        assert_eq!(older1.uids_to_fetch.last(), Some(&420));
        assert!(older1.has_more_older);

        // Case 2: 300 UIDs fall within 90 days, count limit 200 caps it to newest 200
        let since_300: Vec<u32> = (201..=500).collect();
        let plan2 = compute_initial_window_with_since(&all_uids, Some(&since_300), 200);
        assert_eq!(plan2.uids_to_fetch.len(), 200);
        assert_eq!(plan2.uids_to_fetch[0], 301);
        assert_eq!(plan2.lowest_uid, Some(301));
        assert!(plan2.has_more_older);

        // Case 3: 0 UIDs fall within 90 days (all 500 messages are older)
        let plan3 = compute_initial_window_with_since(&all_uids, Some(&[]), 200);
        assert!(plan3.uids_to_fetch.is_empty());
        assert_eq!(plan3.highest_uid, 500);
        assert_eq!(plan3.lowest_uid, None);
        assert!(plan3.has_more_older);

        // Subsequent incremental sync keeps has_more_older = true and doesn't re-fetch old mail
        let inc3 = compute_incremental_plan(&all_uids, &[], plan3.highest_uid, plan3.lowest_uid);
        assert!(inc3.new_uids.is_empty());
        assert!(inc3.has_more_older);

        // Clicking "加载更早邮件" loads newest 100 from all_uids (401..=500)
        let older3 = compute_load_older_window(&all_uids, plan3.lowest_uid, 100);
        assert_eq!(older3.uids_to_fetch.first(), Some(&401));
        assert_eq!(older3.uids_to_fetch.last(), Some(&500));
        assert!(older3.has_more_older);

        // Case 4: All server UIDs fall within 90 days & count -> has_more_older = false
        let small: Vec<u32> = (1..=30).collect();
        let plan4 = compute_initial_window_with_since(&small, Some(&small), 200);
        assert_eq!(plan4.uids_to_fetch, small);
        assert!(!plan4.has_more_older);
    }
}
