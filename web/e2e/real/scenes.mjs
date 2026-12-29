/** Notifications a turn plays, in Codex's wire shape, for content the double doesn't cover. */
const item = (id, type, extra) => ({ id, type, ...extra });
const started = (body) => ({ method: "item/started", params: { startedAtMs: 1, item: body } });
const completed = (body) => ({ method: "item/completed", params: { completedAtMs: 2, item: body } });

const command = (id, line, output, exitCode) => [
  started(item(id, "commandExecution", { command: line, cwd: "/repo", commandActions: [], status: "inProgress" })),
  { method: "item/commandExecution/outputDelta", params: { itemId: id, delta: output } },
  completed(item(id, "commandExecution", { command: line, cwd: "/repo", commandActions: [], status: "completed", aggregatedOutput: output, exitCode })),
];

/** A command the engine starts and never finishes: the turn ends with the call still open, so it reports no result. */
const unanswered = (id, line, output) => [
  started(item(id, "commandExecution", { command: line, cwd: "/repo", commandActions: [], status: "inProgress" })),
  { method: "item/commandExecution/outputDelta", params: { itemId: id, delta: output } },
];

/** A command whose finished item carries no status and no exit code: the engine ended it with no outcome. */
const noOutcome = (id, line, output) => [
  started(item(id, "commandExecution", { command: line, cwd: "/repo", commandActions: [], status: "inProgress" })),
  { method: "item/commandExecution/outputDelta", params: { itemId: id, delta: output } },
  completed(item(id, "commandExecution", { command: line, cwd: "/repo", commandActions: [], aggregatedOutput: output })),
];

const fileChange = (id, paths) => [
  started(item(id, "fileChange", { status: "inProgress", changes: paths.map((path) => ({ path, kind: { type: "update" }, diff: "" })) })),
  completed(item(id, "fileChange", { status: "completed", changes: paths.map((path) => ({ path, kind: { type: "update" }, diff: "" })) })),
];

const message = (id, text) => [
  started(item(id, "agentMessage", { text: "" })),
  { method: "item/agentMessage/delta", params: { itemId: id, delta: text } },
  completed(item(id, "agentMessage", { text })),
];

/** The render benchmark's reply: 50 KiB of seeded Markdown-like prose, always the same. */
export const BENCH_DELTA_BYTES = 256;
export const BENCH_DELTAS = 200;
export const BENCH_DELTA_MS = 10;
const WORDS = ["orbit", "render", "delta", "thread", "stream", "**bold**", "`code`", "list", "table", "token", "panel", "reply"];
export const benchReply = (() => {
  let seed = 183;
  let text = "";
  while (text.length < BENCH_DELTA_BYTES * BENCH_DELTAS) {
    seed = (seed * 1103515245 + 12345) % 2147483648;
    const word = WORDS[seed % WORDS.length];
    text += seed % 17 === 0 ? `${word}.\n\n` : `${word} `;
  }
  return text.slice(0, BENCH_DELTA_BYTES * BENCH_DELTAS - 4) + "END.";
})();

const MARKDOWN = `## Results

| Planet | Moons |
| --- | --- |
| Earth | 1 |
| Mars | 2 |

Inline math $e^{i\\pi} + 1 = 0$ costs $5 and $6 to print.

$$
\\int_0^1 x^2 \\, dx
$$

\`\`\`mermaid
graph TD
  A[Start] --> B[End]
\`\`\`

See [the readme](README.md:1), [another thread](orbyn://thread/THREAD), and [the docs](https://example.com/docs).

![a square](https://example.com/square.png)

<details>
<summary>More notes</summary>

Hidden detail
</details>
`;

const LIMIT_TEXT = "You've hit your usage limit.";
const limitStop = (resetsAt) => [
  { method: "error", params: { willRetry: false, error: { message: LIMIT_TEXT, codexErrorInfo: "usageLimitExceeded", resetsAt } } },
  { end: "failed" },
];

export const scenes = {
  "subfolder-links": [
    ...message("subfolder-links", "Read [repository path](packages/web/kept.txt:2), [local path](kept.txt:1), [other local path](other.txt:1), and [sibling path](../../README.md)."),
    { method: "turn/diff/updated", params: { diff: "diff --git a/packages/web/kept.txt b/packages/web/kept.txt\n--- a/packages/web/kept.txt\n+++ b/packages/web/kept.txt\n@@ -1 +1 @@\n-child-base\n+child-diff-new\n" } },
  ],
  cite: message("cite", "Alpha sentence about caching.\n\nBeta sentence about retries."),
  "file-link": message("file-link", "Line three is in [the notes](notes.txt:3)."),
  "pull-link": message("pull-link", "See [the pull request](https://github.com/o/r/pull/42)."),
  limit: limitStop(4102444800),
  "limit-open": limitStop(undefined),
  get "limit-soon"() {
    return limitStop(Math.floor(Date.now() / 1000) + 2);
  },
  // Two pictures the checkout holds as SVG text, and one path it does not.
  media: [
    { write: { path: "shot-a.svg", text: '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#2a6"/></svg>\n' } },
    { write: { path: "shot-b.svg", text: '<svg xmlns="http://www.w3.org/2000/svg" width="20" height="40"><rect width="20" height="40" fill="#26a"/></svg>\n' } },
    ...message("media", "Here: ![first](shot-a.svg) and ![second](shot-b.svg), but not ![third](gone.svg)."),
  ],
  timeline: [
    started(item("rs1", "reasoning", {})),
    { method: "item/reasoning/summaryTextDelta", params: { itemId: "rs1", summaryIndex: 0, delta: "planning" } },
    completed(item("rs1", "reasoning", {})),
    ...message("note", "I'll look around first."),
    ...command("c1", "ls -la", "\u001b[32mREADME.md\u001b[0m\n", 0),
    ...command("c2", "cat missing.txt", "cat: missing.txt: No such file\n", 1),
    ...fileChange("f1", ["src/a.ts", "src/b.ts"]),
    started(item("w1", "webSearch", { query: "tides" })),
    completed(item("w1", "webSearch", { query: "tides" })),
    { method: "turn/plan/updated", params: { explanation: null, plan: [{ step: "Read", status: "completed" }, { step: "Write", status: "inProgress" }] } },
    { method: "turn/diff/updated", params: { diff: "diff --git a/src/a.ts b/src/a.ts\n--- a/src/a.ts\n+++ b/src/a.ts\n@@ -1 +1 @@\n-a\n+b\n" } },
    ...message("final", "All **done**."),
  ],
  live: [
    ...command("l1", "npm test", "running\n", 0),
    started(item("l2", "commandExecution", { command: "sleep 100", cwd: "/repo", commandActions: [], status: "inProgress" })),
    { method: "item/commandExecution/outputDelta", params: { itemId: "l2", delta: "tick\n" } },
    { hold: true },
  ],
  // One command that prints forty lines, goes on for a while and then ends, with the turn still open after it:
  // a person can watch the output follow its end, then see it become a capped block in the same row.
  "long-live": (() => {
    const output = Array.from({ length: 40 }, (_, n) => `line ${n + 1}`).join("\n") + "\n";
    const body = { command: "seq 40", cwd: "/repo", commandActions: [] };
    return [
      started(item("ll1", "commandExecution", { ...body, status: "inProgress" })),
      { method: "item/commandExecution/outputDelta", params: { itemId: "ll1", delta: output } },
      { wait: 6000 },
      completed(item("ll1", "commandExecution", { ...body, status: "completed", aggregatedOutput: output, exitCode: 0 })),
      { hold: true },
    ];
  })(),
  "trace-batch": [
    ...Array.from({ length: 43 }, (_, n) => command(`trace${n}`, `echo trace${n}`, `trace${n}\n`, 0)).flat(),
    { hold: true },
  ],
  "tool-outcomes": [
    ...fileChange("changed", ["a.ts", "b.ts"]),
    started(item("failed", "mcpToolCall", { server: "files", tool: "Write", arguments: { path: "refused.ts" }, status: "inProgress" })),
    completed(item("failed", "mcpToolCall", { server: "files", tool: "Write", arguments: { path: "refused.ts" }, status: "failed", error: "Write refused" })),
    ...message("outcome-final", "Only the successful edit is counted."),
  ],
  // The four outcomes in one turn: a pass with exit 0, a failure with exit 1, a call the engine never
  // answered, and a call it finished without an outcome.
  "tool-rows": [
    ...command("row1", "npm test auth", "ok 3 tests\n", 0),
    ...command("row2", "npm run lint", "2 problems (1 error)\n", 1),
    ...unanswered("row3", "git fetch origin", "Fetching origin\n"),
    ...noOutcome("row4", "npm run build", "built in 2s\n"),
    ...message("row-final", "The lint failed and the fetch never came back."),
  ],
  // Two commands, the second never answered: the group's own line counts it apart from the one that passed.
  "tool-no-result": [
    ...command("nr1", "ls -la", "README.md\n", 0),
    ...unanswered("nr2", "git fetch origin", "Fetching origin\n"),
    ...message("nr-final", "The fetch ended without a result."),
  ],
  // Two commands, the second finished with neither status nor exit code: an item with no outcome.
  "tool-unknown": [
    ...command("un1", "ls -la", "README.md\n", 0),
    ...noOutcome("un2", "npm run build", "built in 2s\n"),
    ...message("un-final", "The build reported no outcome."),
  ],
  // Two commands, the second still open when the person stops: an interrupted run makes it unknown, not unanswered.
  "tool-stopped": [
    ...command("st1", "ls -la", "README.md\n", 0),
    ...unanswered("st2", "npm run build", "building\n"),
    { hold: true },
  ],
  // Two commands, the second never answered, and the turn then ends failed (not stopped): the run's own
  // outcome is failed, so the page reads the open call as unanswered, not as interrupted.
  "tool-failed": [
    ...command("tf1", "ls -la", "README.md\n", 0),
    ...unanswered("tf2", "git fetch origin", "Fetching origin\n"),
    ...message("tf-partial", "Fetching the remote."),
    { end: "failed", error: { message: "The engine stopped: disk full" } },
  ],
  deaf: [...command("d1", "sleep 100", "tick\n", 0), { deaf: true }],
  edit: [
    started(item("e1", "fileChange", { status: "inProgress", changes: [{ path: "notes.txt", kind: { type: "update" }, diff: "" }] })),
    { write: { path: "notes.txt", text: "changed by the agent\n" } },
    completed(item("e1", "fileChange", { status: "completed", changes: [{ path: "notes.txt", kind: { type: "update" }, diff: "" }] })),
    ...message("e2", "Edited."),
  ],
  markdown: message("md", MARKDOWN),
  empty: command("q1", "true", "", 0),
  subagent: [
    started(item("sa1", "collabAgentToolCall", { tool: "spawnAgent", status: "inProgress", agentPath: "researcher" })),
    { hold: true },
  ],
  plan: message("pl", `Here is the plan.

<proposed_plan>
# Tidy the readme

${Array.from({ length: 30 }, (_, at) => `- Step ${at + 1}`).join("\n")}
</proposed_plan>`),
  commitlink: [{ headLink: (href) => message("c1", `Landed in [this commit](${href}).`) }],
  usage: [
    { method: "thread/tokenUsage/updated", params: { tokenUsage: { total: { totalTokens: 600 }, last: { totalTokens: 20 }, modelContextWindow: 1000 } } },
    ...message("us", "Counted."),
  ],
  large: [
    { method: "turn/diff/updated", params: { diff: ["a", "b", "c"].map((name) => `diff --git a/${name} b/${name}\n--- a/${name}\n+++ b/${name}\n@@ -1 +1 @@\n-x\n+y\n`).join("") } },
    ...message("lg", "Changed a lot."),
  ],
  long: message("ln", Array.from({ length: 120 }, (_, at) => `Paragraph ${at + 1} of a long answer.`).join("\n\n")),
  stream: [
    ...message("st", Array.from({ length: 60 }, (_, at) => `Streamed line ${at + 1}.`).join("\n\n")),
    // The run is paced to outlast a loaded box: the spec opens a panel and wheels it while ticks still arrive, and a run that
    // ended first would fold the turn and leave no tick to wait for.
    ...Array.from({ length: 40 }, (_, at) => [
      { wait: 400 },
      started(item(`s${at}`, "agentMessage", { text: "" })),
      { method: "item/agentMessage/delta", params: { itemId: `s${at}`, delta: `Tick ${at}.` } },
      completed(item(`s${at}`, "agentMessage", { text: `Tick ${at}.` })),
    ]).flat(),
  ],
  bench: [
    started(item("bn", "agentMessage", { text: "" })),
    ...Array.from({ length: BENCH_DELTAS }, (_, at) => [
      { wait: BENCH_DELTA_MS },
      { method: "item/agentMessage/delta", params: { itemId: "bn", delta: benchReply.slice(at * BENCH_DELTA_BYTES, (at + 1) * BENCH_DELTA_BYTES) } },
    ]).flat(),
    completed(item("bn", "agentMessage", { text: benchReply })),
  ],
  failure: [
    ...message("partial", "Starting."),
    { end: "failed", error: { message: "The engine stopped: disk full" } },
  ],
};

// Performance baseline (local only): 50 items per turn, half replies and half commands.
// The inspector keys items by thread and id. A new engine process can restart its turn counter.
export const chunkScene = (prefix) => Array.from({ length: 25 }, (_, n) => [
  ...message(`${prefix}-cm${n}`, `Reply ${n}: ${"the agent explains a step of the change in plain words. ".repeat(4)}`),
  ...command(`${prefix}-cc${n}`, `npm test -- --grep case${n}`, `ok case${n}\n`.repeat(3), 0),
]).flat();
