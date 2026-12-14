use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Maximum number of recent activity entries retained in memory.
pub const MAX_ACTIVITY_ENTRIES: usize = 50;

/// Semantic severity/state for an entry in the workspace Activity Log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActivityLevel {
    #[default]
    Info,
    Working,
    Success,
    Warning,
    Error,
}

/// One structured operational event shown in the Status Area and expandable Activity Drawer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub id: u64,
    pub level: ActivityLevel,
    pub title: String,
    pub detail: Option<String>,
    pub created_epoch_secs: u64,
}

impl ActivityEntry {
    /// Human-friendly relative age relative to `now_epoch_secs`.
    pub fn age_label(&self, now_epoch_secs: u64) -> String {
        let diff = now_epoch_secs.saturating_sub(self.created_epoch_secs);
        if diff < 5 {
            "just now".to_owned()
        } else if diff < 60 {
            format!("{diff}s ago")
        } else if diff < 3600 {
            format!("{}m ago", diff / 60)
        } else {
            format!("{}h ago", diff / 3600)
        }
    }
}

/// Pure, UI-agnostic status & activity feed (survives UI client swaps).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityLog {
    next_id: u64,
    entries: Vec<ActivityEntry>,
    pub unread_count: usize,
}

impl Default for ActivityLog {
    fn default() -> Self {
        Self::new()
    }
}

impl ActivityLog {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            entries: Vec::new(),
            unread_count: 0,
        }
    }

    /// Record a new activity entry using the current wall-clock time.
    pub fn push(
        &mut self,
        level: ActivityLevel,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> u64 {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.push_at(level, title, detail, now)
    }

    /// Deterministic push with an explicit timestamp (ideal for unit tests).
    pub fn push_at(
        &mut self,
        level: ActivityLevel,
        title: impl Into<String>,
        detail: Option<String>,
        created_epoch_secs: u64,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.entries.push(ActivityEntry {
            id,
            level,
            title: title.into(),
            detail,
            created_epoch_secs,
        });
        if self.entries.len() > MAX_ACTIVITY_ENTRIES {
            let excess = self.entries.len() - MAX_ACTIVITY_ENTRIES;
            self.entries.drain(0..excess);
        }
        if matches!(
            level,
            ActivityLevel::Success | ActivityLevel::Warning | ActivityLevel::Error
        ) {
            self.unread_count = self.unread_count.saturating_add(1);
        }
        id
    }

    pub fn latest(&self) -> Option<&ActivityEntry> {
        self.entries.last()
    }

    pub fn entries(&self) -> &[ActivityEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn mark_seen(&mut self) {
        self.unread_count = 0;
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.unread_count = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_log_records_evicts_and_tracks_unread() {
        let mut log = ActivityLog::new();
        assert!(log.is_empty());

        log.push_at(ActivityLevel::Info, "Ready", None, 100);
        assert_eq!(log.unread_count, 0);

        log.push_at(
            ActivityLevel::Success,
            "Exported 500 rows",
            Some("/tmp/crawl.csv".into()),
            120,
        );
        assert_eq!(log.unread_count, 1);
        assert_eq!(log.latest().unwrap().title, "Exported 500 rows");
        assert_eq!(log.latest().unwrap().age_label(135), "15s ago");

        log.mark_seen();
        assert_eq!(log.unread_count, 0);

        for i in 0..(MAX_ACTIVITY_ENTRIES + 10) {
            log.push_at(ActivityLevel::Info, format!("Event {i}"), None, 200 + i as u64);
        }
        assert_eq!(log.len(), MAX_ACTIVITY_ENTRIES);
        assert_eq!(
            log.latest().unwrap().title,
            format!("Event {}", MAX_ACTIVITY_ENTRIES + 9)
        );

        log.clear();
        assert!(log.is_empty());
    }
}
