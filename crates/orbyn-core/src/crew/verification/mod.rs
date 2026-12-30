pub(in crate::crew) use orbyn_crew::checks;
pub(in crate::crew) mod person_check;
pub(in crate::crew) mod prove_head;
pub(in crate::crew) mod settle;
pub(in crate::crew) mod task_checks;
pub(in crate::crew) mod thread_gate;
pub(in crate::crew) mod verify;

/// A successful test process may have filtered or skipped every test.
pub(super) fn cargo_tests_passed(stdout: &[u8]) -> bool {
    String::from_utf8_lossy(stdout).lines().any(|line| {
        line.strip_prefix("test result: ok. ")
            .and_then(|s| s.split_once(" passed;"))
            .is_some_and(|(count, _)| count.parse::<usize>().is_ok_and(|n| n > 0))
    })
}

pub(super) fn node_tests_passed(stdout: &[u8]) -> bool {
    let output = String::from_utf8_lossy(stdout);
    // Node counts a file as one pass even when it registered no tests.
    let empty_files = output
        .lines()
        .filter_map(|line| line.strip_prefix("ok ")?.split_once(" - "))
        .filter(|(_, name)| {
            matches!(
                name.rsplit_once('.'),
                Some((_, "js" | "mjs" | "cjs" | "ts" | "mts" | "cts"))
            )
        })
        .count();
    output
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("# pass "))
        .and_then(|count| count.parse::<usize>().ok())
        .is_some_and(|n| n > empty_files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complexity_test_evidence_requires_a_real_pass() {
        assert!(!cargo_tests_passed(
            b"test result: ok. 0 passed; 0 failed; 1 ignored"
        ));
        assert!(cargo_tests_passed(
            b"test result: ok. 2 passed; 0 failed\ntest result: ok. 0 passed;"
        ));
        assert!(!node_tests_passed(b"# tests 2\n# pass 0\n# skipped 2"));
        assert!(!node_tests_passed(b"1..0\nok 1 - empty.js\n1..1\n# pass 1"));
        assert!(node_tests_passed(
            b"1..0\nok 1 - empty.js\nok 2 - works\n# pass 2"
        ));
        assert!(!cargo_tests_passed(b""));
        assert!(!node_tests_passed(b""));
    }
}
