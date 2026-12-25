#!/usr/bin/env python3
"""Find where a repository's structure is worst: oversized files, flat folders, hotspots.

Reads only tracked files (`git ls-files`), so ignored and vendored code is skipped.
Exit codes: 0 ok, 1 baseline regression (--check), 2 usage error.
"""
import argparse
from fnmatch import fnmatch
import json
import subprocess
import sys
from collections import Counter
from pathlib import Path, PurePosixPath

SOURCE_EXT = {
    '.py', '.js', '.jsx', '.mjs', '.cjs', '.ts', '.tsx', '.go', '.rs', '.java', '.kt', '.cs', '.swift',
    '.c', '.h', '.cc', '.cpp', '.hpp', '.rb', '.php', '.scala', '.sh', '.sql', '.vue', '.svelte', '.css', '.scss',
}
SKIP_NAMES = {'package-lock.json', 'yarn.lock', 'pnpm-lock.yaml', 'Cargo.lock', 'poetry.lock', 'go.sum', 'Gemfile.lock'}
SKIP_MARKERS = ('.min.', '.generated.', '.gen.', '.pb.', '_pb2', '.d.ts', '.bundle.')
TEST_DIRS = {'test', 'tests', '__tests__', 'spec', 'specs'}


class UsageError(Exception):
    pass


def git(root, *args):
    result = subprocess.run(['git', '-C', str(root), *args], capture_output=True, text=True)
    if result.returncode != 0:
        raise UsageError(f'git {" ".join(args)} failed in {root}: {result.stderr.strip()}')
    return result.stdout


def is_source(path):
    name = PurePosixPath(path).name
    if name in SKIP_NAMES or any(marker in name for marker in SKIP_MARKERS):
        return False
    return PurePosixPath(path).suffix.lower() in SOURCE_EXT


def is_test(path):
    pure = PurePosixPath(path)
    name = pure.name
    return (bool(TEST_DIRS & set(pure.parts[:-1])) or '.test.' in name or '.spec.' in name
            or name.startswith('test_') or pure.stem.endswith('_test'))


def count_lines(file):
    """Line count of a text file, or None when it is binary or unreadable."""
    try:
        data = file.read_bytes()
    except OSError:
        return None
    if b'\0' in data:
        return None
    return data.count(b'\n') + (1 if data and not data.endswith(b'\n') else 0)


def excluded(path, patterns):
    return any(fnmatch(path, pattern) or fnmatch(path, pattern.rstrip('/') + '/*') for pattern in patterns)


def tracked_sources(root, exclude=()):
    sizes = {}
    for path in git(root, 'ls-files', '-z').split('\0'):
        if path and is_source(path) and not excluded(path, exclude) and (root / path).is_file():
            lines = count_lines(root / path)
            if lines is not None:
                sizes[path] = lines
    return sizes


def churn(root, since):
    out = git(root, 'log', f'--since={since} days ago', '--name-only', '--pretty=format:', '--no-renames', '-z')
    # -z keeps unusual names (non-ASCII, newlines) byte-identical to `ls-files -z`; commits are joined by newlines.
    return Counter(name.lstrip('\n') for name in out.split('\0') if name.lstrip('\n'))


def flat_folders(sizes, max_flat):
    counts = Counter(str(PurePosixPath(path).parent) for path in sizes)
    return {folder: n for folder, n in counts.items() if n > max_flat}


def build_report(root, cap, max_flat, since, top, exclude=()):
    sizes = tracked_sources(root, exclude)
    commits = churn(root, since)
    hot = [{'path': p, 'lines': n, 'commits': commits[p], 'score': n * commits[p]}
           for p, n in sizes.items() if commits[p]]
    hot.sort(key=lambda row: (-row['score'], row['path']))
    return {
        'cap': cap, 'max_flat': max_flat, 'exclude': list(exclude), 'since_days': since, 'source_files': len(sizes),
        'oversized': sorted(({'path': p, 'lines': n, 'test': is_test(p)} for p, n in sizes.items() if n > cap),
                            key=lambda row: (-row['lines'], row['path'])),
        'flat': sorted(({'folder': f, 'files': n} for f, n in flat_folders(sizes, max_flat).items()),
                       key=lambda row: (-row['files'], row['folder'])),
        'hotspots': hot[:top],
    }


def render(report):
    lines = [f"{report['source_files']} source files; cap {report['cap']} lines, "
             f"flat folder limit {report['max_flat']}, churn window {report['since_days']} days", '']
    lines.append(f"Files over {report['cap']} lines: {len(report['oversized'])}")
    lines += [f"  {r['lines']:>6}  {r['path']}{'  (test)' if r['test'] else ''}" for r in report['oversized']]
    lines.append(f"\nFolders with more than {report['max_flat']} source files: {len(report['flat'])}")
    lines += [f"  {r['files']:>6}  {r['folder']}" for r in report['flat']]
    lines.append('\nHotspots (commits x lines), refactor these first')
    lines.append(f"  {'score':>8} {'commits':>7} {'lines':>6}  path")
    lines += [f"  {r['score']:>8} {r['commits']:>7} {r['lines']:>6}  {r['path']}" for r in report['hotspots']]
    return '\n'.join(lines)


def baseline_of(report):
    return {'cap': report['cap'], 'max_flat': report['max_flat'], 'exclude': report['exclude'],
            'files': {r['path']: r['lines'] for r in report['oversized']},
            'folders': {r['folder']: r['files'] for r in report['flat']}}


def compare(baseline, current):
    """Return (regressions, improvements) of the current report against a baseline."""
    bad, good = [], []
    old_files, old_folders = baseline['files'], baseline['folders']
    now_files = {r['path']: r['lines'] for r in current['oversized']}
    now_folders = {r['folder']: r['files'] for r in current['flat']}
    for path, lines in now_files.items():
        if path not in old_files:
            bad.append(f'new file over the cap: {path} ({lines} lines)')
        elif lines > old_files[path]:
            bad.append(f'file grew: {path} {old_files[path]} -> {lines} lines')
    for folder, files in now_folders.items():
        if folder not in old_folders:
            bad.append(f'new flat folder: {folder} ({files} files)')
        elif files > old_folders[folder]:
            bad.append(f'folder gained files: {folder} {old_folders[folder]} -> {files}')
    for path, lines in old_files.items():
        if path not in now_files or now_files[path] < lines:
            good.append(f'file shrank or fixed: {path} {lines} -> {now_files.get(path, "under cap")}')
    for folder, files in old_folders.items():
        if folder not in now_folders or now_folders[folder] < files:
            good.append(f'folder shrank or fixed: {folder} {files} -> {now_folders.get(folder, "under limit")}')
    return bad, good


def counts(value):
    return isinstance(value, dict) and all(isinstance(k, str) and type(v) is int and v >= 0 for k, v in value.items())


def load_baseline(path):
    try:
        data = json.loads(Path(path).read_text())
        if not isinstance(data, dict) or not counts(data.get('files')) or not counts(data.get('folders')):
            raise ValueError('"files" and "folders" must map paths to counts')
        if any(key in data and (type(data[key]) is not int or data[key] < 1) for key in ('cap', 'max_flat')):
            raise ValueError('"cap" and "max_flat" must be positive integers')
        exclude = data.get('exclude', [])
        if not isinstance(exclude, list) or not all(isinstance(g, str) for g in exclude):
            raise ValueError('"exclude" must be a list of globs')
        return data
    except (OSError, ValueError) as error:
        raise UsageError(f'cannot read baseline {path}: {error}')


DEFAULT_CAP = 600
DEFAULT_MAX_FLAT = 15


def parse_args(argv):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--root', default='.', help='git repository to audit (default: current directory)')
    parser.add_argument('--cap', type=int, default=None, help=f'line cap per source file (default {DEFAULT_CAP})')
    parser.add_argument('--max-flat', type=int, default=None,
                        help=f'source files allowed directly in a folder (default {DEFAULT_MAX_FLAT})')
    parser.add_argument('--since', type=int, default=180, help='churn window in days (default 180)')
    parser.add_argument('--top', type=int, default=15, help='hotspots to list (default 15)')
    parser.add_argument('--exclude', action='append', default=None, metavar='GLOB',
                        help='skip matching paths, e.g. vendored code (repeatable; recorded in the baseline)')
    parser.add_argument('--json', action='store_true', help='print JSON')
    parser.add_argument('--write-baseline', metavar='FILE',
                        help='record oversized files and flat folders; refuses to record regressions over an existing file')
    parser.add_argument('--accept-regressions', action='store_true',
                        help='with --write-baseline, record new or grown entries after a reviewer agreed to them')
    parser.add_argument('--check', metavar='FILE', help='exit 1 when the baseline is exceeded or stale')
    return parser.parse_args(argv)


def run(args):
    root = Path(git(Path(args.root).resolve(), 'rev-parse', '--show-toplevel').strip())
    if any(value is not None and value < 1 for value in (args.cap, args.max_flat, args.since, args.top)):
        raise UsageError('--cap, --max-flat, --since and --top must be at least 1')
    baseline = load_baseline(args.check) if args.check else None
    previous = baseline
    if previous is None and args.write_baseline and Path(args.write_baseline).exists():
        previous = load_baseline(args.write_baseline)
    if args.check:  # compare with the limits the baseline was recorded with
        args.cap = previous.get('cap', DEFAULT_CAP)
        args.max_flat = previous.get('max_flat', DEFAULT_MAX_FLAT)
        args.exclude = previous.get('exclude', [])
    else:  # preserve recorded settings on --write-baseline unless explicitly overridden
        if args.cap is None:
            args.cap = previous.get('cap', DEFAULT_CAP) if previous else DEFAULT_CAP
        if args.max_flat is None:
            args.max_flat = previous.get('max_flat', DEFAULT_MAX_FLAT) if previous else DEFAULT_MAX_FLAT
        if args.exclude is None:
            args.exclude = previous.get('exclude', []) if previous else []
    report = build_report(root, args.cap, args.max_flat, args.since, args.top, args.exclude)
    bad, good = compare(previous, report) if previous else ([], [])
    if args.write_baseline:
        if bad and not args.accept_regressions:
            print('\n'.join(['Regressions:', *bad, f'Baseline {args.write_baseline} left unchanged. Fix them, or pass '
                              '--accept-regressions once a reviewer agreed to record them.']))
            return 1
        Path(args.write_baseline).write_text(json.dumps(baseline_of(report), indent=2, sort_keys=True) + '\n')
        print(f'Baseline written to {args.write_baseline}: {len(report["oversized"])} oversized files, '
              f'{len(report["flat"])} flat folders.')
        return 0
    if baseline is None:
        print(json.dumps(report, indent=2) if args.json else render(report))
        return 0
    if args.json:
        print(json.dumps({'regressions': bad, 'improvements': good}, indent=2))
    else:
        if bad:
            print('\n'.join(['Regressions:', *bad]))
        if good:
            print('\n'.join(['Improved:', *good]))
        if good and not bad:
            print(f'The baseline is stale. Lock in the gain: rerun with --write-baseline {args.check} and commit it.')
        if not bad and not good:
            print('Structure check passed.')
    # An improvement also fails until the baseline is rewritten, so a fixed problem cannot come back unseen.
    return 1 if bad or good else 0


def main(argv=None):
    try:
        return run(parse_args(argv))
    except UsageError as error:
        print(f'structure-audit: {error}', file=sys.stderr)
        return 2


if __name__ == '__main__':
    sys.exit(main())
