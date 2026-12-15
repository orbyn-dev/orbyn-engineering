//! The daily digest's device notification (KC10): how many things waited since it was last claimed and how many still do, and
//! the once-a-day claim that hands the digest to the first window that asks. A thing that waited is an item a window announced
//! (`crew_needs_you_notified`), so the count is what the person was told about, not a recount of tasks; it is still open when
//! the same wait is on the needs-you list now. Read only apart from the claim row.

use orbyn_contracts as wire;

use crate::app::Core;
use crate::crew::needs_you::Scope;
use crate::crew::wire_name;
use crate::error::Result;
use crate::util::unix_now;

impl Core {
    /// `(waited, still_open)` since the last claim, or since `window_start` when the digest was never claimed.
    pub(in crate::crew::autopilot::merge) fn digest_waited(
        &self,
        window_start: i64,
    ) -> Result<(u32, u32)> {
        let from = self.store.crew_digest_last_claim()?.unwrap_or(window_start);
        let noticed = self.store.crew_needs_you_noticed_since(from)?;
        let current = self.needs_you_all(Scope::Device)?;
        let open = noticed
            .iter()
            .filter(|(kind, id, since)| {
                current.iter().any(|item| {
                    wire_name(&item.kind) == *kind && item.id == *id && item.since == *since
                })
            })
            .count();
        Ok((to_u32(noticed.len()), to_u32(open)))
    }

    /// A window asks for today's digest notification. It is given once per local day, after the stored send time has passed
    /// and only when the digest is not quiet; a day with nothing to say is not used up, so a later ask the same day can still
    /// claim it. With no offset stored the local day cannot be resolved and nothing is claimed.
    pub fn crew_digest_claim(&self) -> Result<wire::AutopilotDigestClaim> {
        self.crew_preview_only()?;
        let now = unix_now();
        let none = wire::AutopilotDigestClaim {
            claimed: false,
            digest: None,
        };
        let Some(day) = self.crew_digest_due_day(now)? else {
            return Ok(none);
        };
        let digest = self.autopilot_digest(now, Some(24))?;
        if digest.quiet || !self.store.claim_crew_digest_day(day, now)? {
            return Ok(none);
        }
        Ok(wire::AutopilotDigestClaim {
            claimed: true,
            digest: Some(digest),
        })
    }
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}
