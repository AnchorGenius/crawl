//! Tracks failed database writes during one crawl run.

/// Failed writes in a row that show that the database does not recover.
const MAX_FAILED_WRITES_IN_A_ROW: u32 = 3;

#[derive(Debug, Default)]
pub(crate) struct StorageHealth {
    failed_in_a_row: u32,
    failed_total: usize,
    last_error: String,
}

impl StorageHealth {
    /// Note the result of one write. Returns true when the write worked.
    pub(crate) fn note<T>(&mut self, result: &Result<T, String>) -> bool {
        match result {
            Ok(_) => {
                self.failed_in_a_row = 0;
                true
            }
            Err(err) => {
                self.failed_in_a_row += 1;
                self.failed_total += 1;
                self.last_error.clone_from(err);
                false
            }
        }
    }

    /// Return true when more work makes no sense, because results cannot be saved.
    pub(crate) fn is_down(&self) -> bool {
        self.failed_in_a_row >= MAX_FAILED_WRITES_IN_A_ROW
    }

    /// Plain message for the operator, or `None` when every write worked.
    pub(crate) fn failure_message(&self) -> Option<String> {
        if self.failed_total == 0 {
            return None;
        }
        let stopped = if self.is_down() {
            "The crawl stopped early."
        } else {
            "Some results are missing."
        };
        Some(format!(
            "The database could not save the crawl results ({}). {stopped} Check the free disk \
             space and the access rights of the database file. Then start the crawl again.",
            self.last_error
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_failures_in_a_row_mean_the_database_is_down() {
        let failed = Err::<(), _>("disk is full".to_owned());
        let mut health = StorageHealth::default();
        assert_eq!(health.failure_message(), None);

        assert!(!health.note(&failed));
        assert!(!health.note(&failed));
        assert!(!health.is_down());
        assert!(health.note(&Ok(())), "a good write starts the count again");
        assert!(!health.note(&failed));
        assert!(!health.note(&failed));
        assert!(!health.is_down());
        let message = health.failure_message().expect("message");
        assert!(message.contains("disk is full") && message.contains("missing"));

        assert!(!health.note(&failed));
        assert!(health.is_down());
        let message = health.failure_message().expect("message");
        assert!(message.contains("stopped early"));
    }
}
