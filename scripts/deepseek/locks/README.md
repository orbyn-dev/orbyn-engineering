# Committed consumer dependency locks

The bundled DeepSeek Harness runtime installs the pinned local packages (packed from the
pinned source) plus their external npm dependencies into a throwaway consumer tree. Before
this directory existed, those external ranges resolved from the live registry on every
build, so a package published between two runs changed the runtime bytes without any
repository change (R32 saw @aws-sdk/core 3.982.0 -> 3.982.1, @smithy/core 3.43.1 -> 3.43.2
and 13 AWS SDK packages drift).

These are the committed consumer lockfiles. The build copies the lock for the host OS into
the consumer and runs pnpm install --frozen-lockfile, so every external package version and
integrity is fixed by review.

## Files

| File | Targets | sha256 of decompressed lockfile |
| --- | --- | --- |
| consumer-darwin.yaml.gz | darwin-arm64, darwin-x64 | in scripts/deepseek-pin.json consumerLocks |
| consumer-win32.yaml.gz | win32-x64, win32-arm64 | in scripts/deepseek-pin.json consumerLocks |

The lock is OS-scoped in pnpm (observed in R31/R32 artifacts: x64 and arm64 on the same OS
produced the same lock hash; macOS and Windows differ in optional dependencies and local
pack tarball integrities), so the pin maps all four build targets to their OS lock and
requires those targets' expected hash to match.

The files are gzipped (about 134 KB each) because the uncompressed pnpm-lock.yaml is about
19.6k lines and 1.8 MB; a raw lockfile would exceed the pull-request size gate. The pinned
sha256 is always the hash of the decompressed YAML, which is also what the staged
SOURCE_MANIFEST.json and runtime-packages.json record as consumerLockfileSha256.

## What is pinned, and what is normalised

The committed lock is normalised:
- Every external package resolution keeps its integrity (sha512). A registry or proxy
  serving different bytes for the same pinned version fails pnpm's integrity check.
- Integrities for the local file:../pack-dsh/* and file:../pack-vendor/* tarballs are
  stripped. Those tarballs are produced in the same build from the pinned source, and their
  bytes vary across build hosts (generated client type maps and source maps carry build
  paths), even though the staged, pruned runtime files are identical. Local packages are
  verified by runtime.files.sha256 and the runtime SBOM instead.
- The lock must be portable: no absolute build paths; every file: specifier must point at
  ../pack-dsh/ or ../pack-vendor/. consumer/lock.mjs enforces both when normalising and when
  reading a committed lock.

## Build behaviour

build-runtime.mjs:
1. reads the committed lock for process.platform-process.arch and checks its decompressed
   hash against the pin before doing any upstream build (fail fast);
2. copies it to <work>/consumer/pnpm-lock.yaml and runs
   pnpm install --ignore-scripts --config.node-linker=hoisted --config.package-import-method=copy --config.minimum-release-age=0 --frozen-lockfile;
   --config.minimum-release-age=0 is required because pnpm 11's release-age policy rejects
   frozen locks containing entries published within its window; the reviewed pin is the gate;
3. checks the lock hash again after install; it must still equal the pin;
4. stages the normalised lock at app/node_modules/.pnpm/lock.yaml, and records the same
   expected/actual hash in SOURCE_MANIFEST.json and runtime-packages.json.

Failure modes:
- pin expected hash differs from the committed lock -> fails before packing
  ("The committed consumer lock ... is ..., not the pinned ...");
- committed lock is missing or not normalised -> fails before packing;
- consumer package.json specifiers differ from the committed lock -> pnpm
  --frozen-lockfile fails with ERR_PNPM_OUTDATED_LOCKFILE;
- registry serves different tarball bytes for a pinned external version -> pnpm fails with
  ERR_PNPM_TARBALL_INTEGRITY;
- lock changes during the frozen install -> build fails after install.

## Refresh (pin bump or new OS lock)

The lock is resolved afresh only with the explicit --update-consumer-lock flag, never by a
release run. On each target OS (macOS and Windows; the two architectures share the OS lock):

    node scripts/deepseek/build-runtime.mjs --source-repo <clone at the pin> --out /tmp/r33-stage \
      --work /tmp/r33-work --node <Node 26.13.1> --node-license <node LICENSE> --pnpm <pnpm 11.28.5> \
      --skip-install --skip-build --skip-checkout-smoke --skip-packaged-smoke --skip-sessions \
      --update-consumer-lock

This resolves the live registry graph, normalises the lock, writes
scripts/deepseek/locks/consumer-<os>.yaml.gz and updates both targets sharing that file in
scripts/deepseek-pin.json. Review the package versions in the git diff (gunzip -c the lock),
verify on both OSes, and commit the lockfiles and pin together. The other OS lock is
untouched until refreshed there.

To encode an already generated pnpm lockfile without building (for example from a
downloaded release-evidence lock):

    node scripts/deepseek/consumer/lock.mjs --encode <pnpm-lock.yaml> --out scripts/deepseek/locks/consumer-darwin.yaml.gz
    # add/replace the consumerLocks entries in scripts/deepseek-pin.json with the printed sha256

## Verification

    node scripts/deepseek/consumer/lock.mjs --check
    node scripts/deepseek/verify-pin.mjs
    node --test scripts/deepseek/consumer/lock.test.mjs scripts/deepseek/pin.test.mjs scripts/deepseek/release-workflow.test.mjs

The staged runtime verifier (verify-runtime.mjs / verifyRuntimeDir / release-checks) also
requires the staged SOURCE_MANIFEST.json and runtime-packages.json consumerLockfileSha256 to
equal the pin's expected hash for the target platform.

## Offline / frozen behaviour

- Frozen install never resolves ranges: it installs exactly the pinned versions and
  verifies external integrities. A warm pnpm store can install with --offline (tested
  locally after one online install); a fresh CI store fetches the pinned tarballs from the
  registry once, then verifies their pinned integrities.
- Because the lock is checked before network work and frozen, a registry version published
  after the pin does not affect the build; updating to it is a reviewed pin/lock refresh.
