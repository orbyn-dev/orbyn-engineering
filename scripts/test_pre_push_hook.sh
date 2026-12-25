#!/bin/sh
# Tests .githooks/pre-push in a throwaway git repository with stub cargo and npm.
# Run: sh scripts/test_pre_push_hook.sh
set -u
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM
fails=0
passes=0

ok() { passes=$((passes + 1)); echo "ok   $1"; }
bad() { fails=$((fails + 1)); echo "FAIL $1"; }
assert() { # $1 = name, rest = test command
  name=$1; shift
  if "$@"; then ok "$name"; else bad "$name"; fi
}
has() { grep -q -- "$1" "$2"; }
lacks() { ! grep -q -- "$1" "$2"; }

# Stub tools: record every call; fail on request through the environment.
mkdir "$tmp/bin"
cat > "$tmp/bin/cargo" <<'EOF'
#!/bin/sh
echo "cargo $*" >> "$STUB_LOG"
[ -z "${STUB_FMT_FAIL:-}" ] || exit 1
case "$*" in
  "test -p orbyn-contracts")
    [ -z "${STUB_CONTRACTS_FAIL:-}" ] || exit 1
    [ -z "${STUB_STALE:-}" ] || echo "// stale" >> web/src/generated/Device.ts
    ;;
esac
EOF
cat > "$tmp/bin/npm" <<'EOF'
#!/bin/sh
echo "npm $*" >> "$STUB_LOG"
[ -z "${STUB_NPM_FAIL:-}" ]
EOF
cat > "$tmp/bin/node" <<'EOF'
#!/bin/sh
echo "node $*" >> "$STUB_LOG"
[ -z "${STUB_NODE_FAIL:-}" ]
EOF
chmod +x "$tmp/bin/cargo" "$tmp/bin/npm" "$tmp/bin/node"
export STUB_LOG="$tmp/calls.log"
export PATH="$tmp/bin:$PATH"

zeros=0000000000000000000000000000000000000000

# A repo with a bare origin, main pushed, and the hook copied in.
setup() {
  rm -rf "$tmp/origin.git" "$tmp/work"
  git init -q --bare "$tmp/origin.git"
  git init -q -b main "$tmp/work"
  (
    cd "$tmp/work" || exit 1
    git config user.email t@example.com; git config user.name t
    mkdir -p .githooks scripts scripts/counterexamples crates/x web/src/generated engine-host/src docs
    cp "$here/.githooks/pre-push" .githooks/pre-push
    for s in test_check_rust_arch check_rust_arch test_check_ci_required_names check_ci_required_names \
             test_ci_timing test_main_red; do
      printf 'import os, sys\nsys.exit(int(os.environ.get("STUB_PY_FAIL") == "%s"))\n' "$s" > "scripts/$s.py"
    done
    cat > scripts/counterexamples/test_gate.py <<'EOF'
import os, unittest
class GateTest(unittest.TestCase):
    def test_gate(self):
        with open(os.environ["STUB_LOG"], "a") as log:
            log.write("unittest counterexamples\n")
        if os.environ.get("STUB_COUNTEREXAMPLES_FAIL") == "1":
            self.fail("counterexamples gate failed")
if __name__ == "__main__":
    unittest.main()
EOF
    echo base > crates/x/lib.rs; echo base > web/src/a.ts; echo base > web/src/generated/Device.ts; echo base > engine-host/src/a.mjs; echo base > engine-host/entitlements.plist; echo base > docs/a.md
    git add -A; git commit -q -m base
    git remote add origin "$tmp/origin.git"
    git push -q origin main 2>/dev/null
    git fetch -q origin
    git checkout -q -b feat
  )
  : > "$STUB_LOG"
  unset STUB_FMT_FAIL STUB_NPM_FAIL STUB_NODE_FAIL STUB_PY_FAIL STUB_CONTRACTS_FAIL STUB_STALE STUB_COUNTEREXAMPLES_FAIL
}

# Commits a change to one file on the feature branch and runs the hook as git push would.
run_hook() { # $1 = file to change; output in $tmp/out, status in $?
  (
    cd "$tmp/work" || exit 1
    echo "change $$" >> "$1"
    git add -A; git commit -q -m change
    sha=$(git rev-parse HEAD)
    echo "refs/heads/feat $sha refs/heads/feat $zeros" | sh .githooks/pre-push
  ) > "$tmp/out" 2>&1
}

setup
STUB_FMT_FAIL=1 run_hook crates/x/lib.rs; code=$?
assert "formatting failure blocks" test "$code" -ne 0
assert "failing command is shown" has "FAILED: cargo fmt --all --check" "$tmp/out"

setup
(cd "$tmp/work" && echo "web" >> web/src/a.ts && git add -A && git commit -q -m "first on feat")
run_hook docs/a.md; code=$?
assert "new branch compares full range against origin/main" has "SKIPPED web check" "$tmp/out"
assert "new branch does not fall back to all checks when origin/main exists" lacks "could not compare with the upstream or origin/main" "$tmp/out"
assert "new branch diff against origin/main excludes untouched rust checks" lacks "cargo" "$STUB_LOG"

setup
run_hook crates/x/lib.rs; code=$?
assert "clean push passes" test "$code" -eq 0
assert "clean push ran cargo fmt" has "cargo fmt --all --check" "$STUB_LOG"
assert "clean push ran the contracts generation test" has "cargo test -p orbyn-contracts" "$STUB_LOG"
assert "runs only the contracts test, no other test, build or clippy" test "$(grep -Ec '^cargo (build|clippy|test)' "$STUB_LOG")" -eq 1
assert "required-names check ran" has "check_ci_required_names" "$tmp/out"
assert "ci timing tests ran" has "python3 scripts/test_ci_timing.py" "$tmp/out"
assert "main red tests ran" has "python3 scripts/test_main_red.py" "$tmp/out"
assert "counterexamples gate unit tests ran" has "unittest counterexamples" "$STUB_LOG"
assert "scripts node:test files ran" has "node --test scripts/host-plan.test.mjs scripts/node-host-check.test.mjs scripts/smoke-app-install.test.mjs" "$STUB_LOG"

setup
STUB_CONTRACTS_FAIL=1 run_hook crates/x/lib.rs; code=$?
assert "contracts generation failure blocks" test "$code" -ne 0
assert "contracts generation failure is named" has "FAILED: cargo test -p orbyn-contracts" "$tmp/out"

setup
STUB_STALE=1 run_hook crates/x/lib.rs; code=$?
assert "stale generated types block" test "$code" -ne 0
assert "stale generated types are named" has "FAILED: web/src/generated is stale" "$tmp/out"

setup
STUB_PY_FAIL=check_ci_required_names run_hook scripts/x.py; code=$?
assert "script check failure blocks" test "$code" -ne 0
assert "script failure is named" has "FAILED: python3 scripts/test_check_ci_required_names.py" "$tmp/out"

setup
STUB_PY_FAIL=test_main_red run_hook scripts/x.py; code=$?
assert "main red test failure blocks" test "$code" -ne 0
assert "main red test failure is named" has "FAILED: python3 scripts/test_main_red.py" "$tmp/out"

setup
STUB_COUNTEREXAMPLES_FAIL=1 run_hook crates/x/lib.rs; code=$?
assert "counterexamples gate failure blocks" test "$code" -ne 0
assert "counterexamples gate failure is named" has "FAILED: python3 -m unittest discover -s scripts/counterexamples -p" "$tmp/out"

setup
STUB_NODE_FAIL=1 run_hook scripts/x.py; code=$?
assert "scripts node:test failure blocks" test "$code" -ne 0
assert "scripts node:test failure is named" has "FAILED: node --test scripts/host-plan.test.mjs" "$tmp/out"

setup
run_hook web/src/a.ts; code=$?
assert "web without node_modules passes" test "$code" -eq 0
assert "web skip is announced with the reason" has "SKIPPED web check.*node_modules is missing" "$tmp/out"
assert "web skip does not run npm" lacks "npm" "$STUB_LOG"
assert "web only change skips rust checks" lacks "cargo" "$STUB_LOG"
assert "web only change skips the scripts unit tests" lacks "node" "$STUB_LOG"

setup
mkdir "$tmp/work/web/node_modules"
run_hook web/src/a.ts; code=$?
assert "web with node_modules runs npm run check" has "npm run check" "$STUB_LOG"
assert "web check passes when npm passes" test "$code" -eq 0
setup
mkdir "$tmp/work/web/node_modules"
STUB_NPM_FAIL=1 run_hook web/src/a.ts; code=$?
assert "web check failure blocks" test "$code" -ne 0

setup
run_hook engine-host/src/a.mjs; code=$?
assert "engine-host without node_modules passes" test "$code" -eq 0
assert "engine-host skip is announced with the reason" has "SKIPPED engine-host check.*node_modules is missing" "$tmp/out"
assert "engine-host skip does not run npm" lacks "npm" "$STUB_LOG"
assert "engine-host only change skips rust checks" lacks "cargo" "$STUB_LOG"
assert "engine-host only change skips the scripts unit tests" lacks "node" "$STUB_LOG"

setup
mkdir "$tmp/work/engine-host/node_modules"
run_hook engine-host/src/a.mjs; code=$?
assert "engine-host with node_modules runs npm test" has "npm test" "$STUB_LOG"
assert "engine-host check passes when npm passes" test "$code" -eq 0

setup
mkdir "$tmp/work/engine-host/node_modules"
STUB_NPM_FAIL=1 run_hook engine-host/src/a.mjs; code=$?
assert "engine-host check failure blocks" test "$code" -ne 0

setup
mkdir "$tmp/work/engine-host/node_modules"
run_hook engine-host/entitlements.plist; code=$?
assert "engine-host entitlements change runs rust checks" has "cargo fmt --all --check" "$STUB_LOG"
assert "engine-host entitlements change runs engine-host tests" has "npm test" "$STUB_LOG"
assert "engine-host entitlements change passes when both pass" test "$code" -eq 0

setup
run_hook docs/a.md; code=$?
assert "no relevant changes passes" test "$code" -eq 0
assert "no relevant changes runs nothing" test ! -s "$STUB_LOG"
assert "no relevant changes says so" has "nothing to run" "$tmp/out"

setup
(cd "$tmp/work" && sh .githooks/pre-push < /dev/null) > "$tmp/out" 2>&1; code=$?
assert "no changes by hand passes" test "$code" -eq 0

# End to end: git push honours core.hooksPath and --no-verify.
setup
(
  cd "$tmp/work" || exit 1
  git config core.hooksPath .githooks
  echo more >> crates/x/lib.rs; git add -A; git commit -q -m change
  STUB_FMT_FAIL=1 git push -q origin feat
) > "$tmp/out" 2>&1; code=$?
assert "git push is blocked by the hook" test "$code" -ne 0
assert "blocked push left origin without the branch" test -z "$(git -C "$tmp/origin.git" branch --list feat)"
(cd "$tmp/work" && STUB_FMT_FAIL=1 git push -q --no-verify origin feat) > "$tmp/out" 2>&1; code=$?
assert "--no-verify skips the hook" test "$code" -eq 0

# The installer sets and prints the undo.
setup
(cd "$tmp/work" && cp "$here/scripts/install-hooks.sh" scripts/ && sh scripts/install-hooks.sh) > "$tmp/out" 2>&1
assert "installer sets core.hooksPath" test "$(git -C "$tmp/work" config core.hooksPath)" = ".githooks"
assert "installer prints the undo" has "git config --unset core.hooksPath" "$tmp/out"

echo "$passes passed, $fails failed"
[ "$fails" -eq 0 ]
