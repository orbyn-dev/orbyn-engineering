use orbyn_contracts::{CrewError, Thread};

use crate::app::Core;
use crate::crew::tool::invalid;
use crate::settings::preferences::CREW_MIN_FREE_GB;

/// Why a worker cannot start on a volume with `free` bytes: below the `floor_gb` floor it
/// carries the free space. A volume whose free space cannot be read never blocks.
pub(in crate::crew) fn low_disk_reason(free: Option<u64>, floor_gb: u64) -> Option<String> {
    let free = free?;
    if free >= floor_gb.saturating_mul(1024 * 1024 * 1024) {
        return None;
    }
    Some(format!(
        "Not started: {} free, Crew needs {} GB. Free space and try again.",
        free_text(free),
        floor_gb
    ))
}

/// Checks `path`'s volume against `floor_gb`: returns `(free_bytes, reason)` when below the
/// floor, or `None` when free space meets the floor or the volume cannot be read.
pub(in crate::crew) fn low_disk_check(
    path: &std::path::Path,
    floor_gb: u64,
) -> Option<(u64, String)> {
    let free = crate::host::disk::free_bytes(path)?;
    low_disk_reason(Some(free), floor_gb).map(|reason| (free, reason))
}

/// `bytes` as the disk refusal says it: whole MiB below a gibibyte, else GiB to one decimal.
pub(in crate::crew) fn free_text(bytes: u64) -> String {
    const GIB: u64 = 1024 * 1024 * 1024;
    if bytes < GIB {
        return format!("{} MB", bytes / (1024 * 1024));
    }
    let tenths = u128::from(bytes) * 10 / u128::from(GIB);
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

impl Core {
    /// The configured minimum free disk space in GB (`crew_min_free_gb`, default 5 GB; stored 0 is 5 GB).
    pub(in crate::crew) fn crew_min_free_gb(&self) -> u64 {
        match self.preference(CREW_MIN_FREE_GB, None) {
            Ok(value) => value.as_u64(),
            Err(error) => {
                tracing::warn!(
                    %error,
                    "the crew disk floor could not be read, so 5 GB is the floor"
                );
                None
            }
        }
        .filter(|gigabytes| *gigabytes > 0)
        .unwrap_or(5)
    }

    /// Refuses creating a start or worktree when the first readable path's volume has less free space
    /// than `crew_min_free_gb`. A volume that cannot be read never blocks.
    pub(in crate::crew) async fn refuse_low_disk_at(
        &self,
        primary: &std::path::Path,
        fallback: Option<&std::path::Path>,
    ) -> Result<(), CrewError> {
        let floor_gb = self.crew_min_free_gb();
        let primary = primary.to_path_buf();
        let fallback = fallback.map(std::path::Path::to_path_buf);
        let refused = tokio::task::spawn_blocking(move || {
            let free = crate::host::disk::free_bytes(&primary)
                .or_else(|| fallback.as_deref().and_then(crate::host::disk::free_bytes))?;
            low_disk_reason(Some(free), floor_gb).map(|reason| (free, reason))
        })
        .await
        .map_err(|error| invalid(error.to_string()))?;
        match refused {
            Some((free, reason)) => Err(CrewError::disk_low(reason, free, floor_gb)),
            None => Ok(()),
        }
    }

    /// Refuses a start when the volume that holds the lead thread's folder has less free space than the
    /// `crew_min_free_gb` preference (default 5 GB; a stored 0 from an old install is 5 GB now). A volume
    /// that cannot be read does not block the start.
    pub(super) async fn refuse_low_disk(&self, lead: &Thread) -> Result<(), CrewError> {
        self.refuse_low_disk_at(std::path::Path::new(&lead.cwd), None)
            .await
    }
}
