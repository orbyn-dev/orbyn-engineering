//! Local security review persistence.
use super::{Result, Store, Transaction};

impl Store {
    /// Serialize private review writes with other mutations. Review records
    /// are local and never append to a public thread event stream.
    pub fn commit_security_review<T>(
        &self,
        work: impl FnOnce(&Transaction<'_>) -> Result<T>,
    ) -> Result<T> {
        self.commit(|tx, _| work(tx))
    }
}
