#!/usr/bin/env python3
"""Tests for the Rust architecture check that CI runs on every Rust change."""

import unittest

from check_rust_arch import MAX_LINES, compare, scan, stale_exceptions

BIG = "x\n" * (MAX_LINES + 1)
OK = "x\n" * MAX_LINES


class RustArch(unittest.TestCase):
    def test_new_long_file_fails_and_baselined_one_passes(self):
        files = {"crates/orbyn-core/src/a.rs": BIG, "crates/orbyn-core/src/b.rs": OK}
        current = scan(files)
        self.assertEqual(list(current["long_files"]), ["crates/orbyn-core/src/a.rs"])
        self.assertEqual(len(compare(current, {})[0]), 1)
        self.assertEqual(compare(current, current), ([], []))

    def test_growth_fails_and_shrink_only_notices(self):
        baseline = {"long_files": {"crates/orbyn-core/src/a.rs": MAX_LINES + 2}}
        grown = scan({"crates/orbyn-core/src/a.rs": BIG + "y\ny\ny\n"})
        self.assertEqual(len(compare(grown, baseline)[0]), 1)
        shrunk = scan({"crates/orbyn-core/src/a.rs": BIG})
        failures, notices = compare(shrunk, baseline)
        self.assertEqual((failures, len(notices)), ([], 1))

    def test_stale_baseline_entries_fail(self):
        baseline = {"long_files": {"crates/orbyn-core/src/a.rs": MAX_LINES + 1}, "orbynd_store_refs": {"crates/orbynd/src/s.rs": 1}}
        failures, _ = compare(scan({}), baseline)
        self.assertEqual(len(failures), 2)

    def test_grouped_use_and_comments(self):
        grouped = {"crates/orbynd/src/s.rs": "use orbyn_core::{Core, store::Store};\n"}
        self.assertEqual(scan(grouped)["orbynd_store_refs"], {"crates/orbynd/src/s.rs": 1})
        multi = {"crates/orbynd/src/s.rs": "use orbyn_core::{\n    Core,\n    store::Store,\n};\n"}
        self.assertEqual(scan(multi)["orbynd_store_refs"], {"crates/orbynd/src/s.rs": 1})
        direct_store = {"crates/orbynd/src/s.rs": "use orbyn_store::Store;\n"}
        self.assertEqual(scan(direct_store)["orbynd_store_refs"], {"crates/orbynd/src/s.rs": 1})
        commented = {"crates/orbynd/src/s.rs": '// use orbyn_core::store::Store;\n/* Command::new("git") */\n'}
        self.assertEqual(scan(commented)["orbynd_store_refs"], {})
        self.assertEqual(scan(commented)["orbynd_git_spawns"], {})

    def test_orbynd_git_spawn_fails(self):
        # Routed through child_env, so only the "no git spawn in the service" rule speaks.
        files = {"crates/orbynd/src/routes.rs": 'fn r() {\n    let c = Command::new("git");\n    child_env::for_tool(&mut c);\n}\n'}
        failures, _ = compare(scan(files), {})
        self.assertEqual(len(failures), 1)
        self.assertEqual(compare(scan(files), scan(files)), ([], []))

    def test_git_spawn_outside_orbynd_is_not_the_orbynd_rule(self):
        files = {"crates/orbyn-core/src/git.rs": 'fn run() {\n    let c = Command::new("git");\n    child_env::for_tool(&mut c);\n}\n'}
        self.assertEqual(compare(scan(files), {}), ([], []))

    # ---- spawns must go through host::child_env (account-threat-model control 2) ----

    def spawn_failures(self, files):
        return compare(scan(files), {})[0]

    def test_a_spawn_outside_a_routed_function_fails(self):
        bare = {"crates/orbyn-core/src/x.rs": 'fn run() {\n    let _ = Command::new("kill").status();\n}\n'}
        failures = self.spawn_failures(bare)
        self.assertEqual(len(failures), 1)
        self.assertIn("child_env", failures[0])
        for wrapper in ("std::process::Command::new", "tokio::process::Command::new", "CommandBuilder::new"):
            files = {"crates/orbyn-core/src/x.rs": f'fn run() {{\n    let c = {wrapper}("p");\n}}\n'}
            self.assertEqual(len(self.spawn_failures(files)), 1, wrapper)

    def test_a_spawn_in_a_function_that_routes_passes(self):
        for call in ("child_env::for_tool(&mut c);", "crate::host::child_env::for_engine(&mut c);", "let plan = child_env::for_terminal(true);"):
            files = {"crates/orbyn-core/src/x.rs": f'fn run() {{\n    let mut c = Command::new("p");\n    {call}\n}}\n'}
            self.assertEqual(self.spawn_failures(files), [], call)

    def test_routing_in_another_function_does_not_count(self):
        files = {"crates/orbyn-core/src/x.rs": 'fn a() {\n    child_env::for_tool(&mut c);\n}\n\nfn b() {\n    let _ = Command::new("kill").status();\n}\n'}
        self.assertEqual(len(self.spawn_failures(files)), 1)

    def test_a_method_in_an_impl_is_judged_by_its_own_body(self):
        routed = 'impl A {\n    fn kill(&self) {\n        let mut c = Command::new("p");\n        child_env::for_tool(&mut c);\n    }\n}\n'
        bare = 'impl A {\n    fn kill(&self) {\n        let _ = Command::new("p").status();\n    }\n}\n'
        self.assertEqual(self.spawn_failures({"crates/orbyn-core/src/x.rs": routed}), [])
        self.assertEqual(len(self.spawn_failures({"crates/orbyn-core/src/x.rs": bare})), 1)

    def test_test_code_and_comments_are_ignored(self):
        in_tests = 'fn ok() {}\n#[cfg(test)]\nmod tests {\n    fn t() {\n        let _ = Command::new("git");\n    }\n}\n'
        self.assertEqual(self.spawn_failures({"crates/orbyn-core/src/x.rs": in_tests}), [])
        gated = '#[cfg(all(test, unix))]\nmod tests {\n    fn t() {\n        let _ = Command::new("git");\n    }\n}\n'
        self.assertEqual(self.spawn_failures({"crates/orbyn-core/src/x.rs": gated}), [])
        commented = '// Command::new("kill")\n/* Command::new("kill") */\nfn a() {}\n'
        self.assertEqual(self.spawn_failures({"crates/orbyn-core/src/x.rs": commented}), [])
        for path in ("crates/orbyn-core/src/x/tests.rs", "crates/orbyn-core/src/x_tests.rs", "crates/orbyn-core/src/testing.rs", "crates/orbynd/tests/t.rs"):
            self.assertEqual(self.spawn_failures({path: 'fn t() {\n    let _ = Command::new("git");\n}\n'}), [], path)
        # Code after a test module is still code.
        after = '#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n\nfn real() {\n    let _ = Command::new("kill").status();\n}\n'
        self.assertEqual(len(self.spawn_failures({"crates/orbyn-core/src/x.rs": after})), 1)

    def test_audited_exceptions_pass_more_fail_and_stale_ones_fail(self):
        from check_rust_arch import SPAWN_EXCEPTIONS

        def at(path, n):
            full = path if path.endswith(".rs") else path + "x.rs"
            return {full: "fn a() {\n" + '    let _ = Command::new("git");\n' * n + "}\n"}

        path, (count, _why) = next(iter(SPAWN_EXCEPTIONS.items()))
        # Exactly the audited number: nothing is said about this path.
        self.assertEqual(self.spawn_failures(at(path, count)), [])
        # One more than audited fails.
        more = [f for f in self.spawn_failures(at(path, count + 1)) if f.startswith(path)]
        self.assertEqual(len(more), 1)
        self.assertIn("unrouted spawns", more[0])
        # None left: the entry is stale and must be removed (judged on the whole tree, by main).
        stale = stale_exceptions(scan({}))
        self.assertEqual(len(stale), len(SPAWN_EXCEPTIONS))
        self.assertTrue(all("no longer has" in f for f in stale))
        self.assertEqual(stale_exceptions(scan(at(path, count))), [f for f in stale if not f.startswith(path)])

    def test_every_audited_exception_says_why(self):
        from check_rust_arch import SPAWN_EXCEPTIONS

        for path, (count, why) in SPAWN_EXCEPTIONS.items():
            self.assertGreater(count, 0, path)
            self.assertGreater(len(why), 20, path)

    def test_orbynd_store_attr_and_test_exclusions(self):
        prod = {
            "crates/orbynd/src/routes/r.rs": (
                "fn f(state: &State) {\n"
                "    state.core.store.list();\n"
                "    state\n"
                "        .core\n"
                "        .store\n"
                "        .get();\n"
                "    let _ = helper(&state.core.store);\n"
                "    flag.store(true, Ordering::SeqCst);\n"
                "}\n"
                "#[cfg(test)]\n"
                "mod tests {\n"
                "    fn t(state: &State) { state.core.store.list(); }\n"
                "}\n"
            ),
            "crates/orbynd/src/routes/r_tests.rs": "fn t(s: &S) { s.core.store.list(); }\n",
            "crates/orbynd/src/routes/fixture.rs": "fn t(s: &S) { s.core.store.list(); }\n",
        }
        self.assertEqual(scan(prod)["orbynd_store_refs"], {"crates/orbynd/src/routes/r.rs": 3})

    def test_aliased_command_spawns_and_git_spawns(self):
        std_alias = {
            "crates/orbynd/src/routes/a.rs": (
                "use std::process::{Command as Process, Stdio};\n"
                'fn run() {\n    let _ = Process::new("git");\n}\n'
            ),
        }
        tokio_alias = {
            "crates/orbynd/src/routes/b.rs": (
                "use tokio::process::Command as Cmd;\n"
                'fn run() {\n    let _ = Cmd::new("git");\n}\n'
            ),
        }
        routed_alias = {
            "crates/orbyn-core/src/a.rs": (
                "use std::process::{Command as Process, Stdio};\n"
                'fn run() {\n    let mut c = Process::new("ls");\n    child_env::for_tool(&mut c);\n}\n'
            ),
            "crates/orbyn-core/src/b.rs": (
                "use tokio::process::Command as Cmd;\n"
                'fn run() {\n    let mut c = Cmd::new("ls");\n    child_env::for_tool(&mut c);\n}\n'
            ),
        }
        for case, path in ((std_alias, "crates/orbynd/src/routes/a.rs"), (tokio_alias, "crates/orbynd/src/routes/b.rs")):
            res = scan(case)
            self.assertEqual(res["orbynd_git_spawns"], {path: 1})
            self.assertEqual(res["unrouted_spawns"], {path: 1})
        self.assertEqual(self.spawn_failures(routed_alias), [])

    def test_desktop_src_tauri_scanning(self):
        import tempfile
        from pathlib import Path
        from check_rust_arch import read_tree

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "crates" / "orbyn-core" / "src").mkdir(parents=True)
            desktop_src = root / "desktop" / "src-tauri" / "src"
            desktop_src.mkdir(parents=True)
            (desktop_src / "big.rs").write_text(BIG, encoding="utf-8")
            (desktop_src / "bare.rs").write_text(
                'fn launch() {\n    let _ = Command::new("helper");\n}\n'
                '#[cfg(test)]\nmod tests {\n    fn t() { let _ = Command::new("test"); }\n}\n',
                encoding="utf-8",
            )
            (desktop_src / "target").mkdir()
            (desktop_src / "target" / "ignored.rs").write_text(BIG, encoding="utf-8")
            res = scan(read_tree(root))
            self.assertEqual(res["long_files"], {"desktop/src-tauri/src/big.rs": MAX_LINES + 1})
            self.assertEqual(res["unrouted_spawns"], {"desktop/src-tauri/src/bare.rs": 1})

    def test_group_import_rules_cover_crew_agents_conversation_plugins(self):
        from check_rust_arch import FORBIDDEN_GROUP_IMPORTS

        for group in ("crew", "agents", "conversation", "plugins"):
            self.assertIn(group, FORBIDDEN_GROUP_IMPORTS)
            self.assertTrue(FORBIDDEN_GROUP_IMPORTS[group], group)
            target = sorted(FORBIDDEN_GROUP_IMPORTS[group])[0]
            files = {f"crates/orbyn-core/src/{group}/bad.rs": f"use crate::{target}::Thing;\n"}
            failures = compare(scan(files), {})[0]
            self.assertEqual(len(failures), 1, (group, target, failures))
            self.assertIn("FORBIDDEN_GROUP_IMPORTS", failures[0])
            allowed = {f"crates/orbyn-core/src/{group}/ok.rs": "fn ok() {}\n"}
            self.assertEqual(compare(scan(allowed), {}), ([], []))
        grouped = {"crates/orbyn-core/src/crew/bad.rs": "use crate::{app::Core, vcs::Change};\n"}
        self.assertEqual(
            scan(grouped)["forbidden_group_imports"],
            {"crates/orbyn-core/src/crew/bad.rs": ["vcs"]},
        )
        ignored = {
            "crates/orbyn-core/src/crew/tests.rs": "use crate::vcs::Change;\n",
            "crates/orbyn-core/src/crew/bad.rs": "#[cfg(test)]\nmod tests { use crate::vcs::Change; }\n",
        }
        self.assertEqual(scan(ignored)["forbidden_group_imports"], {})

    def test_desktop_shell_boundary_blocks_product_crates_sqlite_and_git(self):
        bad = {
            "desktop/src-tauri/src/bad.rs": (
                "use orbyn_core::Core;\n"
                "use rusqlite::Connection;\n"
                'fn run() {\n    let mut c = Command::new("git");\n    crate::child_env::for_tool(&mut c);\n}\n'
            ),
            "desktop/src-tauri/src/tests_ignored.rs": "fn ok() {}\n",
        }
        res = scan(bad)
        self.assertEqual(
            res["desktop_boundary"],
            {"desktop/src-tauri/src/bad.rs": ['Command::new("git")', "orbyn_core", "rusqlite"]},
        )
        failures = compare(res, {})[0]
        self.assertEqual(len(failures), 1, failures)
        self.assertIn("thin desktop shell boundary", failures[0])
        allowed = {
            "desktop/src-tauri/src/ok.rs": (
                "use orbyn_voice::VoiceEngine;\n"
                'fn run() {\n    let mut c = Command::new("caffeinate");\n    crate::child_env::for_tool(&mut c);\n}\n'
            ),
        }
        self.assertEqual(compare(scan(allowed), {}), ([], []))
        test_only = {
            "desktop/src-tauri/src/ok.rs": (
                "#[cfg(test)]\nmod tests {\n    use orbyn_core::Core;\n    fn t() { let _ = rusqlite::Connection::open(\"x\"); }\n}\n"
            ),
        }
        self.assertEqual(scan(test_only)["desktop_boundary"], {})

if __name__ == "__main__":
    unittest.main()
