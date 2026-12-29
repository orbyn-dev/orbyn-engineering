import importlib.util, json, os, subprocess, sys, tempfile, time, unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "boot-baseline.py"
SPEC = importlib.util.spec_from_file_location("boot_baseline", SCRIPT)
MOD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(MOD)
def _make_stub(root: Path, body: str) -> Path:
    stub_py = root / "stub.py"
    stub_py.write_text(body, encoding="utf-8")
    wrapper = root / ("stub.cmd" if os.name == "nt" else "stub.sh")
    if os.name == "nt": wrapper.write_text(f'@echo off\n"{sys.executable}" "{stub_py}" %*\n', encoding="utf-8")
    else: wrapper.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{stub_py}" "$@"\n', encoding="utf-8"); wrapper.chmod(0o755)
    return wrapper

class BootBaselineTests(unittest.TestCase):
    def test_summarize_ms(self) -> None:
        self.assertEqual(MOD.summarize_ms([40.0, 10.0, 20.0, 30.0]), {"median_ms": 25.0, "p95_ms": 40.0, "min_ms": 10.0, "max_ms": 40.0})
        self.assertEqual(MOD.summarize_ms([5.0, 15.0, 25.0])["median_ms"], 15.0)
        with self.assertRaises(ValueError): MOD.summarize_ms([])

    def _run_stub(self, extra: list[str], parent_env: dict[str, str]) -> tuple[dict, list[dict]]:
        with tempfile.TemporaryDirectory() as tmp:
            root, log_path, out_json = Path(tmp), Path(tmp) / "stub.jsonl", Path(tmp) / "out.json"
            wrapper = _make_stub(root, "import json, os, sys\nwith open(os.environ['STUB_LOG'], 'a', encoding='utf-8') as f:\n    f.write(json.dumps({'argv': sys.argv[1:], 'env': os.environ.get('ORBYN_NO_LOGIN_SHELL')}) + '\\n')\nprint(json.dumps({'url': 'http://127.0.0.1:0'}), flush=True)\nsys.stdin.read()\n")
            res = subprocess.run([sys.executable, str(SCRIPT), "--bin", str(wrapper), "--runs", "2", *extra, "--out", str(out_json)], capture_output=True, text=True, encoding="utf-8", env={**os.environ, **parent_env, "STUB_LOG": str(log_path)}, check=True)
            data = json.loads(res.stdout)
            self.assertEqual(json.loads(out_json.read_text(encoding="utf-8")), data)
            logs = [json.loads(ln) for ln in log_path.read_text(encoding="utf-8").splitlines()]
            self.assertFalse(Path(logs[0]["argv"][logs[0]["argv"].index("--data-dir") + 1]).exists())
            return data, logs

    def test_end_to_end(self) -> None:
        d1, l1 = self._run_stub(["--no-login-shell"], {})
        self.assertTrue(d1["no_login_shell"] and all(x["env"] == "1" for x in l1))
        for k in ("binary", "binary_sha256", "git_rev", "cold_ms", "warm_ms", "warm_median_ms", "warm_p95_ms", "warm_min_ms", "warm_max_ms"): self.assertIn(k, d1)
        d2, l2 = self._run_stub([], {"ORBYN_NO_LOGIN_SHELL": "1"})
        self.assertFalse(d2["no_login_shell"] or any(x["env"] is not None for x in l2) or len(d2["warm_ms"]) != 2)

    def test_timeout_stops_the_measured_process(self) -> None:
        # The packaged daemon is one native process. A Windows .cmd launcher
        # leaves its Python child holding stdout after the launcher is stopped.
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "serve").write_text("import time\ntime.sleep(5)\n", encoding="utf-8")
            previous = Path.cwd()
            try:
                os.chdir(root)
                start = time.monotonic()
                with self.assertRaisesRegex(RuntimeError, "orbynd timed out"):
                    MOD.measure_boot(Path(sys.executable), root, os.environ.copy(), timeout_s=0.2)
                self.assertLess(time.monotonic() - start, 1.5)
            finally:
                os.chdir(previous)

if __name__ == "__main__": unittest.main()
