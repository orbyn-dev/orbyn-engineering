//! Review coverage: how many of the lines Crew's agents wrote in merges a person has reviewed. Pure: the merges, their
//! stored hunks and the time provenance began come in, a count goes out.
//!
//! Review here is **merge-level**: a hunk is reviewed when its merge was marked Looks good or Commented. Nothing says a
//! person read a given line, and no count here claims it. A merge from before provenance began, one with no stored hunk
//! and one whose hunks carry no note are "Not measured": they are counted as merges and add no line. Lines nobody
//! confirmed (`Author::Unknown`) count as the agent's, never as a person's.

use std::collections::{BTreeMap, BTreeSet};

use crate::crew::autopilot::{Risk, area_of};
use crate::store::{MergeRecord, StoredHunk};

use super::Author;

/// One merge with its stored hunks.
pub struct MergeProvenance<'a> {
    pub merge: &'a MergeRecord,
    pub hunks: &'a [StoredHunk],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AreaCoverage {
    pub area: String,
    pub merges: u32,
    pub agent_lines: u32,
    pub reviewed_lines: u32,
    pub in_queue_lines: u32,
    pub not_measured_merges: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineCoverage {
    pub engine: String,
    pub model: Option<String>,
    pub agent_lines: u32,
    pub reviewed_lines: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoverageMap {
    /// The earliest time provenance began for the repositories involved. Absent when it never has.
    pub began_unix: Option<i64>,
    /// Merges with measured lines.
    pub merges: u32,
    pub not_measured_merges: u32,
    pub agent_lines: u32,
    pub reviewed_lines: u32,
    pub in_queue_lines: u32,
    pub areas: Vec<AreaCoverage>,
    pub engines: Vec<EngineCoverage>,
}

/// The most file rows returned for a single area's coverage detail.
pub const AREA_COVERAGE_FILES_MAX: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AreaFileCoverage {
    pub path: String,
    pub merges: u64,
    pub agent_lines: u64,
    pub reviewed_lines: u64,
    pub in_queue_lines: u64,
    pub not_in_queue_lines: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AreaCoverageFiles {
    pub merges: u64,
    pub agent_lines: u64,
    pub reviewed_lines: u64,
    pub in_queue_lines: u64,
    pub not_measured_merges: u64,
    pub files: Vec<AreaFileCoverage>,
    pub truncated: bool,
}

/// What a merge's review state means for its lines.
enum Standing {
    Reviewed,
    InQueue,
    Unreviewed,
}

fn standing(merge: &MergeRecord) -> Option<Standing> {
    match merge.review_state.as_str() {
        "looks_good" | "commented" => Some(Standing::Reviewed),
        "waiting" if matches!(Risk::parse(&merge.risk), Some(Risk::High | Risk::Medium)) => {
            Some(Standing::InQueue)
        }
        // A reverted merge's lines are no longer on the branch.
        "reverted" => None,
        _ => Some(Standing::Unreviewed),
    }
}

fn add(total: &mut u32, n: u32) {
    *total = total.saturating_add(n);
}

/// The coverage of `merges` merged at or after `since` (unix seconds, 0 for all). `began` is the time provenance began
/// for each repository, keyed by the merge's `repo`.
pub fn coverage(
    merges: &[MergeProvenance<'_>],
    began: &BTreeMap<String, i64>,
    since: i64,
) -> CoverageMap {
    let mut map = CoverageMap {
        began_unix: began.values().min().copied(),
        ..CoverageMap::default()
    };
    let mut areas: BTreeMap<String, AreaCoverage> = BTreeMap::new();
    let mut engines: BTreeMap<(String, Option<String>), EngineCoverage> = BTreeMap::new();
    for item in merges.iter().filter(|m| m.merge.merged_unix >= since) {
        let Some(standing) = standing(item.merge) else {
            continue;
        };
        let measured = began
            .get(&item.merge.repo)
            .is_some_and(|began| item.merge.merged_unix >= *began)
            && item.hunks.iter().any(|h| h.note_ref.is_some());
        if !measured {
            add(&mut map.not_measured_merges, 1);
            for area in &item.merge.areas {
                let row = areas.entry(area.clone()).or_default();
                add(&mut row.not_measured_merges, 1);
            }
            continue;
        }
        add(&mut map.merges, 1);
        let mut touched = BTreeSet::new();
        for stored in item.hunks {
            // An `Unknown` line counts with the agent's: nobody confirmed it was written by a person.
            let (Author::Agent { engine, model } | Author::Unknown { engine, model }) =
                &stored.hunk.author
            else {
                continue;
            };
            let (len, area) = (stored.hunk.hunk.len, area_of(&stored.hunk.hunk.path));
            let row = areas.entry(area.clone()).or_default();
            let by = engines.entry((engine.clone(), model.clone())).or_default();
            for total in [
                &mut map.agent_lines,
                &mut row.agent_lines,
                &mut by.agent_lines,
            ] {
                add(total, len);
            }
            match standing {
                Standing::Reviewed => {
                    for total in [
                        &mut map.reviewed_lines,
                        &mut row.reviewed_lines,
                        &mut by.reviewed_lines,
                    ] {
                        add(total, len);
                    }
                }
                Standing::InQueue => {
                    add(&mut map.in_queue_lines, len);
                    add(&mut row.in_queue_lines, len);
                }
                Standing::Unreviewed => {}
            }
            touched.insert(area);
        }
        for area in touched {
            add(&mut areas.entry(area).or_default().merges, 1);
        }
    }
    map.areas = areas
        .into_iter()
        .map(|(area, row)| AreaCoverage { area, ..row })
        .collect();
    map.engines = engines
        .into_iter()
        .map(|((engine, model), row)| EngineCoverage {
            engine,
            model,
            ..row
        })
        .collect();
    map
}

fn add_u64(total: &mut u64, n: u64) {
    *total = total.saturating_add(n);
}

/// Per-file coverage inside one `area`, over `merges` merged at or after `since`. Sorted by `agent_lines DESC, path ASC`
/// and capped at [`AREA_COVERAGE_FILES_MAX`].
pub fn area_coverage_files(
    merges: &[MergeProvenance<'_>],
    began: &BTreeMap<String, i64>,
    area: &str,
    since: i64,
) -> AreaCoverageFiles {
    area_coverage_files_capped(merges, began, area, since, AREA_COVERAGE_FILES_MAX)
}

pub(crate) fn area_coverage_files_capped(
    merges: &[MergeProvenance<'_>],
    began: &BTreeMap<String, i64>,
    area: &str,
    since: i64,
    cap: usize,
) -> AreaCoverageFiles {
    let mut out = AreaCoverageFiles::default();
    let mut files: BTreeMap<&str, AreaFileCoverage> = BTreeMap::new();
    for item in merges.iter().filter(|m| m.merge.merged_unix >= since) {
        let Some(standing) = standing(item.merge) else {
            continue;
        };
        let measured = began
            .get(&item.merge.repo)
            .is_some_and(|began| item.merge.merged_unix >= *began)
            && item.hunks.iter().any(|h| h.note_ref.is_some());
        if !measured {
            if item.merge.areas.iter().any(|a| a == area) {
                add_u64(&mut out.not_measured_merges, 1);
            }
            continue;
        }
        let mut touched: BTreeSet<&str> = BTreeSet::new();
        for stored in item.hunks {
            if !matches!(
                stored.hunk.author,
                Author::Agent { .. } | Author::Unknown { .. }
            ) {
                continue;
            }
            if area_of(&stored.hunk.hunk.path) != area {
                continue;
            }
            let len = u64::from(stored.hunk.hunk.len);
            let path = stored.hunk.hunk.path.as_str();
            add_u64(&mut out.agent_lines, len);
            let row = files.entry(path).or_default();
            add_u64(&mut row.agent_lines, len);
            match standing {
                Standing::Reviewed => {
                    add_u64(&mut out.reviewed_lines, len);
                    add_u64(&mut row.reviewed_lines, len);
                }
                Standing::InQueue => {
                    add_u64(&mut out.in_queue_lines, len);
                    add_u64(&mut row.in_queue_lines, len);
                }
                Standing::Unreviewed => {
                    add_u64(&mut row.not_in_queue_lines, len);
                }
            }
            touched.insert(path);
        }
        if !touched.is_empty() {
            add_u64(&mut out.merges, 1);
            for path in touched {
                if let Some(row) = files.get_mut(path) {
                    add_u64(&mut row.merges, 1);
                }
            }
        }
    }
    let mut list: Vec<AreaFileCoverage> = files
        .into_iter()
        .map(|(path, row)| AreaFileCoverage {
            path: path.to_owned(),
            ..row
        })
        .collect();
    list.sort_by(|a, b| {
        (std::cmp::Reverse(a.agent_lines), &a.path)
            .cmp(&(std::cmp::Reverse(b.agent_lines), &b.path))
    });
    out.truncated = list.len() > cap;
    list.truncate(cap);
    out.files = list;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::capacity::{AuthoredHunk, Hunk};
    use crate::crew::fixtures::merge_record;

    const REPO: &str = "/repo";

    fn merge(task: &str, state: &str, risk: &str, at: i64) -> MergeRecord {
        let mut m = merge_record(task, REPO, "main", "x");
        m.review_state = state.to_owned();
        m.risk = risk.to_owned();
        m.merged_unix = at;
        m.areas = vec!["auth/login".to_owned()];
        m
    }

    fn hunk(path: &str, len: u32, author: Author, note: bool) -> StoredHunk {
        StoredHunk {
            hunk: AuthoredHunk {
                hunk: Hunk {
                    path: path.to_owned(),
                    start: 1,
                    len,
                },
                author,
            },
            note_ref: note.then(|| "refs/notes/x".to_owned()),
        }
    }

    fn agent() -> Author {
        Author::Agent {
            engine: "claude".to_owned(),
            model: Some("sonnet".to_owned()),
        }
    }

    fn began(at: i64) -> BTreeMap<String, i64> {
        BTreeMap::from([(REPO.to_owned(), at)])
    }

    fn run(m: &MergeRecord, hunks: &[StoredHunk], began: &BTreeMap<String, i64>) -> CoverageMap {
        coverage(&[MergeProvenance { merge: m, hunks }], began, 0)
    }

    #[test]
    fn looks_good_and_commented_merges_count_their_hunks_as_reviewed() {
        for state in ["looks_good", "commented"] {
            let m = merge("t", state, "high", 100);
            let h = [hunk("auth/login/a.rs", 10, agent(), true)];
            let c = run(&m, &h, &began(50));
            assert_eq!(
                (c.agent_lines, c.reviewed_lines, c.in_queue_lines),
                (10, 10, 0)
            );
            assert_eq!((c.merges, c.not_measured_merges), (1, 0));
            assert_eq!(c.areas[0].area, "auth/login");
            assert_eq!(c.areas[0].reviewed_lines, 10);
            assert_eq!(c.engines[0].reviewed_lines, 10);
        }
    }

    #[test]
    fn a_waiting_high_or_medium_merge_is_in_the_queue_and_a_low_one_is_not() {
        let h = [hunk("web/a.ts", 7, agent(), true)];
        let queued = run(&merge("t", "waiting", "medium", 100), &h, &began(50));
        assert_eq!((queued.in_queue_lines, queued.reviewed_lines), (7, 0));
        let low = run(&merge("t", "waiting", "low", 100), &h, &began(50));
        assert_eq!(
            (low.agent_lines, low.in_queue_lines, low.reviewed_lines),
            (7, 0, 0)
        );
    }

    #[test]
    fn a_merge_before_provenance_began_is_not_measured_and_adds_no_line() {
        let m = merge("t", "looks_good", "high", 40);
        let h = [hunk("a/b/c.rs", 10, agent(), true)];
        let c = run(&m, &h, &began(50));
        assert_eq!((c.merges, c.not_measured_merges, c.agent_lines), (0, 1, 0));
        assert_eq!(c.areas[0].not_measured_merges, 1);
        assert_eq!(c.began_unix, Some(50));
    }

    #[test]
    fn a_merge_with_no_hunk_or_no_note_is_not_measured() {
        let m = merge("t", "looks_good", "high", 100);
        let none = run(&m, &[], &began(50));
        assert_eq!((none.not_measured_merges, none.agent_lines), (1, 0));
        let unnoted = run(&m, &[hunk("a/b/c.rs", 4, agent(), false)], &began(50));
        assert_eq!((unnoted.not_measured_merges, unnoted.agent_lines), (1, 0));
    }

    #[test]
    fn without_a_provenance_start_nothing_is_measured() {
        let m = merge("t", "looks_good", "high", 100);
        let c = run(&m, &[hunk("a/b/c.rs", 4, agent(), true)], &BTreeMap::new());
        assert_eq!(
            (c.began_unix, c.not_measured_merges, c.agent_lines),
            (None, 1, 0)
        );
    }

    #[test]
    fn person_hunks_and_reverted_merges_add_no_agent_line() {
        let h = [
            hunk("a/b/c.rs", 3, Author::Person, true),
            hunk("a/b/d.rs", 5, agent(), true),
        ];
        let c = run(&merge("t", "looks_good", "high", 100), &h, &began(50));
        assert_eq!(c.agent_lines, 5);
        let reverted = run(&merge("t", "reverted", "high", 100), &h, &began(50));
        assert_eq!(
            (
                reverted.merges,
                reverted.not_measured_merges,
                reverted.agent_lines
            ),
            (0, 0, 0)
        );
    }

    #[test]
    fn unknown_lines_count_with_the_agents_and_never_as_a_person() {
        let unknown = Author::Unknown {
            engine: "claude".to_owned(),
            model: Some("sonnet".to_owned()),
        };
        let h = [
            hunk("a/b/c.rs", 3, unknown, true),
            hunk("a/b/d.rs", 5, agent(), true),
            hunk("a/b/e.rs", 7, Author::Person, true),
        ];
        let c = run(&merge("t", "looks_good", "high", 100), &h, &began(50));
        assert_eq!((c.agent_lines, c.reviewed_lines), (8, 8));
        assert_eq!(c.engines.len(), 1);
        assert_eq!(c.engines[0].agent_lines, 8);
    }

    #[test]
    fn since_drops_older_merges_entirely_and_areas_split_by_path() {
        let old = merge("old", "looks_good", "high", 60);
        let new = merge("new", "waiting", "high", 200);
        let h = [
            hunk("auth/login/a.rs", 10, agent(), true),
            hunk("docs/x.md", 6, agent(), true),
        ];
        let all = [
            MergeProvenance {
                merge: &old,
                hunks: &h,
            },
            MergeProvenance {
                merge: &new,
                hunks: &h,
            },
        ];
        let c = coverage(&all, &began(50), 100);
        assert_eq!((c.merges, c.agent_lines, c.in_queue_lines), (1, 16, 16));
        let areas: Vec<_> = c.areas.iter().map(|a| a.area.as_str()).collect();
        assert_eq!(areas, ["auth/login", "docs/x.md"]);
        assert_eq!(c.areas[0].merges, 1);
    }

    #[test]
    fn area_coverage_files_groups_by_path_sorts_and_truncates_at_cap() {
        let m1 = merge("m1", "looks_good", "high", 100);
        let m2 = merge("m2", "waiting", "medium", 110);
        let m3 = merge("m3", "waiting", "low", 120);
        let mut unmeasured = merge("m4", "looks_good", "high", 130);
        unmeasured.areas = vec!["auth/login".to_owned(), "web/app".to_owned()];
        let reverted = merge("m5", "reverted", "high", 140);
        let h1 = [
            hunk("auth/login/a.rs", 10, agent(), true),
            hunk(
                "auth/login/b.rs",
                25,
                Author::Unknown {
                    engine: "claude".into(),
                    model: None,
                },
                true,
            ),
            hunk("auth/login/a.rs", 5, Author::Person, true),
            hunk("web/app/z.ts", 99, agent(), true),
        ];
        let h2 = [
            hunk("auth/login/a.rs", 15, agent(), true),
            hunk("auth/login/c.rs", 10, agent(), true),
        ];
        let h3 = [hunk("auth/login/c.rs", 5, agent(), true)];
        let hr = [hunk("auth/login/a.rs", 50, agent(), true)];
        let all = [
            MergeProvenance {
                merge: &m1,
                hunks: &h1,
            },
            MergeProvenance {
                merge: &m2,
                hunks: &h2,
            },
            MergeProvenance {
                merge: &m3,
                hunks: &h3,
            },
            MergeProvenance {
                merge: &unmeasured,
                hunks: &[],
            },
            MergeProvenance {
                merge: &reverted,
                hunks: &hr,
            },
        ];
        let detail = area_coverage_files(&all, &began(50), "auth/login", 0);
        assert_eq!(
            (
                detail.merges,
                detail.agent_lines,
                detail.reviewed_lines,
                detail.in_queue_lines,
                detail.not_measured_merges,
                detail.truncated,
            ),
            (3, 65, 35, 25, 1, false)
        );
        // Sorted by agent_lines DESC, path ASC: a.rs (25), b.rs (25), c.rs (15).
        assert_eq!(detail.files.len(), 3);
        assert_eq!(
            detail.files[0],
            AreaFileCoverage {
                path: "auth/login/a.rs".into(),
                merges: 2,
                agent_lines: 25,
                reviewed_lines: 10,
                in_queue_lines: 15,
                not_in_queue_lines: 0,
            }
        );
        assert_eq!(
            detail.files[1],
            AreaFileCoverage {
                path: "auth/login/b.rs".into(),
                merges: 1,
                agent_lines: 25,
                reviewed_lines: 25,
                in_queue_lines: 0,
                not_in_queue_lines: 0,
            }
        );
        assert_eq!(
            detail.files[2],
            AreaFileCoverage {
                path: "auth/login/c.rs".into(),
                merges: 2,
                agent_lines: 15,
                reviewed_lines: 0,
                in_queue_lines: 10,
                not_in_queue_lines: 5,
            }
        );

        // Over 200 files truncates to 200 while preserving full totals.
        let many_hunks: Vec<StoredHunk> = (0..205)
            .map(|i| hunk(&format!("auth/login/f{i:03}.rs"), 2, agent(), true))
            .collect();
        let big = area_coverage_files(
            &[MergeProvenance {
                merge: &m1,
                hunks: &many_hunks,
            }],
            &began(50),
            "auth/login",
            0,
        );
        assert!(big.truncated);
        assert_eq!(big.files.len(), AREA_COVERAGE_FILES_MAX);
        assert_eq!(big.agent_lines, 410);
        assert_eq!(big.reviewed_lines, 410);
    }
}
