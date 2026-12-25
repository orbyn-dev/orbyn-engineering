#!/usr/bin/env python3
"""Measure cold and warm orbynd boot latency to the Ready stdout JSON line."""
from __future__ import annotations

import argparse, hashlib, json, math, os, queue, shutil, subprocess, sys, tempfile, threading, time
from pathlib import Path

def summarize_ms(samples: list[float]) -> dict[str, float]:
    if not samples: raise ValueError("samples must not be empty")
    ordered = sorted(samples)
    mid = len(ordered) // 2
    med = ordered[mid] if len(ordered) % 2 else (ordered[mid - 1] + ordered[mid]) / 2.0
    p95 = ordered[min(len(ordered) - 1, max(0, math.ceil(0.95 * len(ordered)) - 1))]
    return {"median_ms": round(med, 2), "p95_ms": round(p95, 2), "min_ms": round(ordered[0], 2), "max_ms": round(ordered[-1], 2)}

def file_sha256(path: Path) -> str:
    d = hashlib.sha256()
    with path.open("rb") as h:
        for chunk in iter(lambda: h.read(65536), b""): d.update(chunk)
    return d.hexdigest()

def git_rev(cwd: Path) -> str:
    try: r = subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=cwd, capture_output=True, text=True)
    except OSError: return "unknown"
    return r.stdout.strip() if r.returncode == 0 and r.stdout.strip() else "unknown"

def _stop_proc(proc: subprocess.Popen[str], reader: threading.Thread | None, force: bool = False) -> None:
    if proc.stdin:
        try: proc.stdin.close()
        except (OSError, ValueError): pass
    if force and proc.poll() is None: proc.terminate()
    for wait_s, act in ((1 if force else 5, proc.terminate), (2, proc.kill)):
        try: proc.wait(timeout=wait_s); break
        except subprocess.TimeoutExpired: act()
    else: proc.wait()
    if reader: reader.join(timeout=2)
    if proc.stdout:
        try: proc.stdout.close()
        except (OSError, ValueError): pass

def _cleanup_dir(path: Path) -> None:
    for _ in range(5):
        try: shutil.rmtree(path); return
        except FileNotFoundError: return
        except OSError: time.sleep(0.05)
    if path.exists(): print(f"warning: failed to remove temp dir {path}", file=sys.stderr)

def measure_boot(binary: Path, data_dir: Path, env: dict[str, str], timeout_s: float = 30.0) -> float:
    cmd = [str(binary), "serve", "--port", "0", "--data-dir", str(data_dir), "--parent-stdin"]
    err_path, proc, reader, timed_out = data_dir / "orbynd-boot-stderr.log", None, None, False
    err_f = err_path.open("w+", encoding="utf-8", errors="replace")
    try:
        t0, q = time.perf_counter(), queue.Queue()
        proc = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=err_f, text=True, encoding="utf-8", errors="replace", env=env)
        def _pump() -> None:
            try:
                for ln in iter(proc.stdout.readline, "") if proc.stdout else (): q.put(ln)
            finally: q.put(None)
        reader = threading.Thread(target=_pump, daemon=True); reader.start()
        deadline = time.monotonic() + timeout_s
        while True:
            rem = deadline - time.monotonic()
            try: line = q.get(timeout=max(0.001, rem)) if rem > 0 else (_ for _ in ()).throw(queue.Empty())
            except queue.Empty: timed_out = True; raise RuntimeError(f"orbynd timed out after {timeout_s}s") from None
            if line is None:
                _stop_proc(proc, reader); reader = None
                err_txt = err_path.read_text(encoding="utf-8", errors="replace").strip() if err_path.exists() else ""
                raise RuntimeError(f"orbynd exited before Ready line (rc={proc.returncode}): {err_txt}")
            try: payload = json.loads(line)
            except json.JSONDecodeError: continue
            if isinstance(payload, dict) and "url" in payload: return round((time.perf_counter() - t0) * 1000.0, 2)
    finally:
        if proc is not None: _stop_proc(proc, reader, force=timed_out)
        for fn in (err_f.close, err_path.unlink):
            try: fn()
            except (OSError, ValueError): pass

def run_baseline(binary: Path, runs: int, no_login_shell: bool) -> dict[str, object]:
    if runs < 1: raise ValueError("--runs must be >= 1")
    tmp_dir, env = Path(tempfile.mkdtemp(prefix="orbyn-boot-")), os.environ.copy()
    if no_login_shell: env["ORBYN_NO_LOGIN_SHELL"] = "1"
    else: env.pop("ORBYN_NO_LOGIN_SHELL", None)
    try: cold_ms, warm_ms = measure_boot(binary, tmp_dir, env), [measure_boot(binary, tmp_dir, env) for _ in range(runs)]
    finally: _cleanup_dir(tmp_dir)
    s = summarize_ms(warm_ms)
    return {"binary": str(binary), "binary_sha256": file_sha256(binary), "git_rev": git_rev(Path(__file__).resolve().parent), "no_login_shell": no_login_shell, "cold_ms": cold_ms, "warm_ms": warm_ms, "warm_median_ms": s["median_ms"], "warm_p95_ms": s["p95_ms"], "warm_min_ms": s["min_ms"], "warm_max_ms": s["max_ms"]}

def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__)
    for f, kw in (("--bin", dict(required=True, type=Path)), ("--runs", dict(type=int, default=5)), ("--no-login-shell", dict(action="store_true")), ("--out", dict(type=Path))): p.add_argument(f, **kw)
    args = p.parse_args(argv)
    text = json.dumps(run_baseline(args.bin.resolve(), args.runs, args.no_login_shell), indent=2)
    print(text)
    if args.out: args.out.parent.mkdir(parents=True, exist_ok=True); args.out.write_text(text + "\n", encoding="utf-8")
    return 0

if __name__ == "__main__": sys.exit(main())
