//! Enforced `Person` route table for `routes::classes`, split into `core` and `crew` so each
//! file stays under the size cap.

mod core;
mod crew;

type EnforcedEntry = (&'static str, &'static str);

const PARTS: &[&[EnforcedEntry]] = &[core::ROUTES, crew::ROUTES];

const fn total_len(parts: &[&[EnforcedEntry]]) -> usize {
    let mut len = 0;
    let mut i = 0;
    while i < parts.len() {
        len += parts[i].len();
        i += 1;
    }
    len
}

const fn concat_enforced<const N: usize>(parts: &[&[EnforcedEntry]]) -> [EnforcedEntry; N] {
    let mut out = [("", ""); N];
    let mut out_i = 0;
    let mut p = 0;
    while p < parts.len() {
        let slice = parts[p];
        let mut i = 0;
        while i < slice.len() {
            out[out_i] = slice[i];
            out_i += 1;
            i += 1;
        }
        p += 1;
    }
    out
}

const ENFORCED_LEN: usize = total_len(PARTS);
static ENFORCED_DATA: [EnforcedEntry; ENFORCED_LEN] = concat_enforced::<ENFORCED_LEN>(PARTS);

/// The `Person` routes that need the person key. Each must also be in [`super::PERSON`], and every
/// `PERSON` route is here.
pub static ENFORCED: &[(&str, &str)] = &ENFORCED_DATA;
