// The engine host is a Node single executable made by copying the running Node and injecting a blob with
// postject. That works only for the Node 22 built from nodejs.org: Homebrew's Node has no single-executable
// fuse, and Node 26 has more than one copy of the sentinel postject looks for.

/** The fuse sentinel postject patches into the copied Node binary. */
export const NODE_SEA_FUSE = "NODE_SEA_FUSE_fce680ab2cc467b6e072b8b5df1996b2";

const NODE_SEA_FUSE_BYTES = Buffer.from(NODE_SEA_FUSE, "latin1");

const DEV_OPT_OUT_NOTE =
  "Engine host is off for this dev run (ORBYN_NO_ENGINE_HOST=1): the app uses the Rust drivers only.";
const NON_DEV_OPT_OUT_NOTE =
  "ORBYN_NO_ENGINE_HOST only applies to npm run dev; a release build always includes the engine host.";

/**
 * Whether this run may skip the engine host. Only the dev script passes `--dev`, so a release or packaged
 * build that inherits `ORBYN_NO_ENGINE_HOST=1` still builds and checks the host. `note` is the one line the
 * caller prints, or null when there is nothing to say.
 */
export function engineHostChoice({ dev, optOut }) {
  if (dev && optOut) return { skip: true, note: DEV_OPT_OUT_NOTE };
  if (optOut) return { skip: false, note: NON_DEV_OPT_OUT_NOTE };
  return { skip: false, note: null };
}

/**
 * Counts the sentinel in a Node executable. `indexOf` walks the buffer natively, so one pass over a ~100 MB
 * binary takes well under a second and the file is never read twice.
 */
export function countSentinel(executableBytes) {
  const bytes = Buffer.isBuffer(executableBytes)
    ? executableBytes
    : Buffer.from(executableBytes.buffer, executableBytes.byteOffset, executableBytes.byteLength);
  let count = 0;
  let index = 0;
  while ((index = bytes.indexOf(NODE_SEA_FUSE_BYTES, index)) !== -1) {
    count += 1;
    index += NODE_SEA_FUSE_BYTES.length;
  }
  return count;
}

/**
 * Why the running Node cannot build the engine host, as one sentence for a person, or null when it can.
 * Pass the binary once (`executableBytes`) or its already counted sentinel (`fuseCount`).
 */
export function hostNodeProblem({ version, executableBytes, fuseCount } = {}) {
  const major = Number.parseInt(String(version).replace(/^v/, ""), 10);
  if (major !== 22) {
    return `Orbyn builds the engine host with Node 22; this is Node ${version}. Install Node 22 from nodejs.org and run again, or set ORBYN_NO_ENGINE_HOST=1 to build without the engine host.`;
  }
  const count = fuseCount ?? countSentinel(executableBytes);
  if (count === 1) return null;
  return "This Node cannot build the engine host (Homebrew's Node, for one, cannot). Install Node 22 from nodejs.org and run again, or set ORBYN_NO_ENGINE_HOST=1 to build without the engine host.";
}
