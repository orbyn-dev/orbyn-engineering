// DEVELOPMENT ONLY. Quote to {bot} preview frames (Pass 624): U2's own reply at 10:41, a Chief reply in the
// parent transcript, and a U4 result whose bot is no longer live in the conversation (the honest refusal).
import { after, botsFixture, click, directMessagesRoute, openBotPane, sessionFixture, workerThreadRoute } from "./crewSessionFrames.mjs";

const quoteBotsRoute = {
  route: "**/api/crew/threads/t-approval/bots",
  json: {
    ...botsFixture,
    bots: botsFixture.bots.map((bot) => bot.bot_id === "build"
      ? { ...bot, bot_name: "U2", state: "dormant", status_label: "Idle · Last reply 10:41", active_task_id: null, queue_depth: 0 }
      : bot),
  },
};
// A short, finished direct conversation: U2's reply at 10:41 with no pending approval or plan dock in the way.
const quoteSessionRoute = {
  route: "**/api/crew/threads/t-approval/session",
  json: {
    ...sessionFixture,
    context: null,
    questions: [],
    shared_tasks: [],
    background_jobs: [],
    notices: [],
    deliverables: [],
    workers: sessionFixture.workers.map((worker, index) => index === 0
      ? { ...worker, group: "settled", status_label: "Idle", plan: [] }
      : worker),
  },
};
const quoteReplyAt = after(10, 41, 0);
const quoteReplyText = "The keyboard check passes after the dialog fix. The trace is attached.";
const quoteWorkerEvent = (seq, ts, event) => ({ seq, thread_id: "w-build", run_id: "run-1", ts, event });
const quoteWorkerEvents = [
  quoteWorkerEvent(1, after(10, 40, 0), { type: "RUN_STARTED", threadId: "w-build", runId: "run-1" }),
  quoteWorkerEvent(2, after(10, 40, 5), { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
  quoteWorkerEvent(3, after(10, 40, 5), { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "You are Crew bot Builder.\n\nTask:\nMake the notification controls shared with the team, with keyboard access." }),
  quoteWorkerEvent(4, after(10, 40, 5), { type: "TEXT_MESSAGE_END", messageId: "u1" }),
  quoteWorkerEvent(5, quoteReplyAt, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
  quoteWorkerEvent(6, quoteReplyAt, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: quoteReplyText }),
  quoteWorkerEvent(7, quoteReplyAt, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
  quoteWorkerEvent(8, quoteReplyAt, { type: "RUN_FINISHED", threadId: "w-build", runId: "run-1", outcome: { type: "success" } }),
];
const quoteWorkerEventsRoute = { route: "**/api/threads/w-build/events*", events: quoteWorkerEvents };
const parentQuoteEvent = (seq, event) => ({
  seq, thread_id: "t-approval", run_id: "r-quote", ts: after(10, 41, seq % 60), event,
});
const chiefReplyText = "The keyboard check now returns Escape to the trigger. The trace is attached to the result.";
const quoteChiefEvents = [
  parentQuoteEvent(1, { type: "RUN_STARTED", threadId: "t-approval", runId: "r-quote" }),
  parentQuoteEvent(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
  parentQuoteEvent(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Make the notification controls shared across the team, with keyboard access." }),
  parentQuoteEvent(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
  parentQuoteEvent(5, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
  parentQuoteEvent(6, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: chiefReplyText }),
  parentQuoteEvent(7, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
  parentQuoteEvent(8, { type: "RUN_FINISHED", threadId: "t-approval", runId: "r-quote", outcome: { type: "success" } }),
];
const quoteChiefEventsRoute = { route: "**/api/threads/t-approval/events*", events: quoteChiefEvents };
const u4ReplyText = "The dialog focus trap is in place. The keyboard fixture is still running.";
const quoteUnavailableEvents = [
  parentQuoteEvent(1, { type: "RUN_STARTED", threadId: "t-approval", runId: "r-quote" }),
  parentQuoteEvent(2, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
  parentQuoteEvent(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Make the notification controls shared across the team, with keyboard access." }),
  parentQuoteEvent(4, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
  parentQuoteEvent(5, { type: "TEXT_MESSAGE_START", messageId: "a1", role: "assistant" }),
  parentQuoteEvent(6, { type: "TEXT_MESSAGE_CONTENT", messageId: "a1", delta: "I'll have the Builder trace the keyboard fixture, then check the result." }),
  parentQuoteEvent(7, { type: "TEXT_MESSAGE_END", messageId: "a1" }),
  parentQuoteEvent(8, {
    type: "CUSTOM", name: "crew.bot_result",
    value: {
      messageId: "crew-bot-u4", taskId: "T-keyboard", botId: "U4", botName: "U4", role: "builder",
      status: "Done", summary: u4ReplyText,
    },
  }),
  parentQuoteEvent(9, { type: "RUN_FINISHED", threadId: "t-approval", runId: "r-quote", outcome: { type: "success" } }),
];
const quoteUnavailableEventsRoute = { route: "**/api/threads/t-approval/events*", events: quoteUnavailableEvents };
const quoteParentRegion = "Add approval timeout handling to the run owner";

export const crewQuoteFrames = {
  // Quote to U2 puts U2's 10:41 reply into U2's own direct draft beside typed text.
  "crew-direct-quote-bot": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [quoteSessionRoute, quoteBotsRoute, workerThreadRoute, quoteWorkerEventsRoute, directMessagesRoute],
    steps: [
      ...openBotPane,
      { do: "fill", label: "Continue U2", value: "Keep the Escape check in the same fixture." },
      { ...click("button", "Quote to U2", { exact: true }), within: "U2 bot session" },
    ],
    wait: 1400,
  },
  // Quote to U2 on the Chief reply lands the Chief excerpt in U2's direct draft; Cite stays for the Chief draft.
  "crew-direct-quote-chief": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [quoteSessionRoute, quoteBotsRoute, workerThreadRoute, quoteWorkerEventsRoute, directMessagesRoute, quoteChiefEventsRoute],
    steps: [
      ...openBotPane,
      { do: "fill", label: "Continue U2", value: "Keep the Escape check in the same fixture." },
      { do: "hover", selector: ".msg-assistant", text: "Escape" },
      { ...click("button", "Quote to U2", { exact: true }), within: quoteParentRegion },
    ],
    wait: 1600,
  },
  // U4's result is in the Chief transcript but U4 is not live; clicking refuses honestly and opens no pane.
  "crew-direct-quote-unavailable": {
    route: "#/threads/t-approval",
    scenario: "crew",
    pre: [quoteSessionRoute, quoteBotsRoute, quoteUnavailableEventsRoute],
    steps: [
      { ...click("button", "Quote to U4", { exact: true }), within: quoteParentRegion },
    ],
    wait: 1200,
  },
};
