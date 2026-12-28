"""Sample the packaged Windows shell's WebView2 renderer working sets."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time

IDLE_SECONDS = 12 * 60
# Classify inside PowerShell. Never send command lines to Python or the report.
# Include the collector itself so a broken query cannot pass as a clean quit.
QUERY = r"""
$ErrorActionPreference = 'Stop'
$filter = "Name='msedgewebview2.exe' OR Name='orbyn-engineering.exe' OR ProcessId=$PID"
$rows = @(Get-CimInstance -ClassName Win32_Process -Filter $filter -Property ProcessId,ParentProcessId,CreationDate,WorkingSetSize,CommandLine,Name)
if ($rows.ProcessId -notcontains $PID) { throw 'Incomplete process snapshot' }
$result = @(foreach ($p in $rows) {
    if ($p.ProcessId -eq $PID) { continue }
    $role = if ($p.Name -eq 'orbyn-engineering.exe') { 'shell' }
            elseif (!$p.CommandLine) { 'unknown' }
            elseif ($p.CommandLine -match '(?:^|\s)"?--type=renderer"?(?:\s|$)') { 'renderer' }
            else { 'other' }
    # Windows PowerShell 5.1 cannot parse an inline if here as a hash value.
    $born = if ($p.CreationDate) { $p.CreationDate.ToFileTimeUtc() } else { $null }
    [pscustomobject]@{
        pid = $p.ProcessId
        parent = $p.ParentProcessId
        born = $born
        role = $role
        bytes = $p.WorkingSetSize
    }
})
ConvertTo-Json -InputObject $result -Compress
"""


def snapshot():
    powershell = Path(os.environ["SystemRoot"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
    result = subprocess.run(
        [powershell, "-NoProfile", "-NonInteractive", "-Command", QUERY],
        capture_output=True, check=True, timeout=30, creationflags=subprocess.CREATE_NO_WINDOW,
    )
    rows = json.loads(result.stdout)
    if not isinstance(rows, list):
        raise ValueError("Invalid process snapshot.")
    return rows


class Session:
    def __init__(self, pid):
        self.pid = pid
        self.shell_birth = None
        self.seen = set()

    def measure(self, rows, quit_sample=False):
        processes = {p["pid"]: p for p in rows}
        if len(processes) != len(rows):
            raise ValueError("Ambiguous process IDs. Repeat the run.")
        shell = processes.get(self.pid)
        if quit_sample:
            if shell and shell["role"] == "shell" and shell["born"] == self.shell_birth:
                raise ValueError("The shell is still running. Quit the app from its tray menu.")
        else:
            if not shell or shell["role"] != "shell" or not shell["born"]:
                raise ValueError("Expected the PID of the running orbyn-engineering.exe.")
            if self.shell_birth is not None and shell["born"] != self.shell_birth:
                raise ValueError("The shell restarted. Repeat the run.")
            self.shell_birth = shell["born"]

        # Keep observed WebView2 processes even if their parent has since exited.
        owned = {}
        if not quit_sample:
            owned[self.pid] = self.shell_birth
        seen_pids = {pid for pid, _ in self.seen}
        while True:
            previous = len(owned)
            for pid, p in processes.items():
                if pid in owned or p["role"] == "shell":
                    continue
                parent = owned.get(p["parent"])
                if parent is None and pid not in seen_pids:
                    continue
                if not p["born"]:
                    raise ValueError("Missing WebView2 creation time.")
                if (pid, p["born"]) in self.seen or (parent and parent <= p["born"]):
                    if p["role"] == "unknown":
                        raise ValueError("Cannot classify a WebView2 child. Check process access.")
                    owned[pid] = p["born"]
                    self.seen.add((pid, p["born"]))
            if previous == len(owned):
                break

        renderers = []
        for pid, born in sorted(owned.items()):
            p = processes[pid]
            if p["role"] == "renderer":
                if not isinstance(p["bytes"], int) or p["bytes"] < 0:
                    raise ValueError("Missing renderer working set.")
                renderers.append({"pid": pid, "created_filetime": str(born), "working_set_bytes": p["bytes"]})
        if not quit_sample and not renderers:
            raise ValueError("No renderer found for the running shell. Keep the main window open.")
        return {"renderers": renderers, "sum_working_set_bytes": sum(r["working_set_bytes"] for r in renderers)}


def prompt(message):
    print(message, "Press Enter to continue.", file=sys.stderr, flush=True)
    input()


def capture(pid, overlay):
    session = Session(pid)
    samples = []
    start = time.monotonic()

    def sample(stage):
        data = session.measure(snapshot(), quit_sample=stage == "quit")
        samples.append({"stage": stage, "elapsed_seconds": round(time.monotonic() - start, 3), **data})
        print(f"{stage} captured.", file=sys.stderr, flush=True)

    def visible(stage):
        print(f"Open {overlay} within 15 seconds. Leave it visible until capture.", file=sys.stderr, flush=True)
        time.sleep(15)
        sample(stage)

    prompt("Keep the main window open with neither overlay loaded.")
    sample("baseline")
    visible("before_hide")
    prompt(f"Confirm {overlay} stayed visible through capture, then hide it.")
    hidden = time.monotonic()
    sample("hidden")
    print("Keep both overlays hidden for at least 12 minutes.", file=sys.stderr, flush=True)
    time.sleep(IDLE_SECONDS + 5)
    if time.monotonic() - hidden < IDLE_SECONDS:
        raise ValueError("Idle interval too short.")
    sample("idle")
    prompt(f"Confirm neither overlay opened. Prepare to reopen {overlay}.")
    visible("reopened")
    prompt(f"Confirm {overlay} reopened and stayed visible through capture. Quit the entire app.")
    sample("quit")
    return {"overlay": overlay, "shell_pid": pid, "shell_created_filetime": str(session.shell_birth),
            "hide_confirmed_seconds": round(hidden - start, 3), "samples": samples}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pid", type=int, help="PID of the packaged orbyn-engineering.exe")
    parser.add_argument("overlay", choices=["menubar", "quick-launcher"])
    parser.add_argument("--out", required=True, type=Path, help="New JSON report file")
    args = parser.parse_args()
    if sys.platform != "win32":
        parser.error("Requires the packaged Windows app and WebView2.")
    if args.out.exists():
        parser.error("Choose a new report path.")
    try:
        report = capture(args.pid, args.overlay)
        with args.out.open("x", encoding="utf-8") as out:
            json.dump(report, out, indent=2)
            out.write("\n")
    except (EOFError, KeyboardInterrupt):
        parser.exit(1, "Capture interrupted.\n")
    except (OSError, subprocess.SubprocessError):
        parser.exit(1, "Could not query Windows processes or write the report.\n")
    except ValueError as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
