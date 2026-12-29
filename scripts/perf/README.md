# Packaged Windows overlay memory

Use this manual check for the [12-minute overlay idle timeout](../../docs/architecture.md#desktop-shell)
in #3440. The sampler reads the working sets of WebView2 renderers associated
with one running Orbyn shell. Run each overlay separately on a fresh app launch.

1. Use the installed Windows build, Python 3.10+ and Windows PowerShell with CIM.
   Keep the computer awake. Start Orbyn and leave its main window open. Avoid
   opening the tray menu or quick launcher before the baseline. Get the PID of
   `orbyn-engineering.exe` from Task Manager's **Details** tab.
2. From the repository root, replace `1234` with that PID. Choose a new output
   file outside the checkout.

   ```powershell
   py -3 scripts/perf/overlay_rss.py 1234 quick-launcher --out "$env:TEMP\launcher.json"
   ```

3. After the baseline, open the requested overlay within 15 seconds. Leave it
   visible until the terminal reports capture. Hide it and confirm in the
   terminal. The script samples again and waits 12 minutes plus five seconds.
   Leave the app idle with both overlays hidden.
4. When prompted, confirm the idle interval, reopen the same overlay within
   15 seconds and leave it visible through capture. Quit Orbyn completely,
   then confirm in the terminal. Press Ctrl+C to discard a mistimed run.
5. Relaunch, get the new PID and repeat with `menubar` and a fresh file.
   Record the build revision, Windows and WebView2 versions, overlay and any
   reopen problems alongside each report. Repeat to check for consistent
   changes. Share the results with #3426 and #4117.

Compare `sum_working_set_bytes` across baseline, before hide, hidden, idle,
reopened and quit. Divide by 1,048,576 for MiB. A renderer can serve multiple
windows and working sets can double-count shared pages. Report observed changes
for the shell as a whole. These samples alone cannot establish attribution to a
particular window or confirm that eviction happened.

The collector checks process ancestry and creation times. After quit it can
still identify previously seen WebView2 processes and their surviving children.
A zero at quit means no tracked renderer was observed at that instant. The
report includes process IDs, creation times (Windows FILETIME strings), elapsed
times and memory counts. PowerShell classifies command lines locally and
discards them before passing results to Python.

Run the fixture tests from the repository root with
`python -m unittest discover -s scripts/perf`. The CIM smoke check runs only on
Windows. Fixture results cannot establish native memory savings.
