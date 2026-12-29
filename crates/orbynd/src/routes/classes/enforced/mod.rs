//! Enforced `Person` route table for `routes::classes`, split into `core` and `crew` so each
//! file stays under the size cap.

mod core;
mod crew;

type EnforcedEntry = (&'static str, &'static str);

const PARTS: &[&[EnforcedEntry]] = &[core::ROUTES, crew::ROUTES];

const ENFORCED_LEN: usize = super::slices_len(PARTS);
static ENFORCED_DATA: [EnforcedEntry; ENFORCED_LEN] =
    super::concat_slices::<EnforcedEntry, ENFORCED_LEN>(PARTS, ("", ""));

/// The `Person` routes that need the person key. Each must also be in [`super::PERSON`], and every
/// `PERSON` route is here.
pub static ENFORCED: &[(&str, &str)] = &ENFORCED_DATA;
