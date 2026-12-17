// DEVELOPMENT ONLY. Fixtures for the Explain Search all-chats frame (crew-search-all-chats).
// The service's whole-message search response, as GET /api/search/messages?q=...&limit=20 returns it:
// one match in the open project, one in another project, and one in a chat that is not in the loaded workspace.
export const allChatsSearchRoute = {
  route: "**/api/search/messages*",
  json: {
    hits: [
      {
        thread_id: "t-tools", thread_title: "Tool call states", project_id: "p-app", message_id: "m-tools-1",
        seq: 42, role: "assistant", ts: "2026-12-16T09:40:00Z",
        snippet: "The keyboard focus returns to the trigger after Escape; the dialog no longer traps it.",
      },
      {
        thread_id: "t-site-approval", thread_title: "Push a preview of the pricing page", project_id: "p-site",
        message_id: "m-site-1", seq: 18, role: "user", ts: "2026-12-16T09:20:00Z",
        snippet: "Check the keyboard path and Escape handling on the pricing preview.",
      },
      {
        thread_id: "t-archived", thread_title: "Archived chat", project_id: "p-app", message_id: "m-arch-1",
        seq: 7, role: "assistant", ts: "2026-12-16T08:30:00Z",
        snippet: "Old keyboard notes from a chat that is no longer listed.",
      },
    ],
    words: ["keyboard", "escape"],
    too_short: false,
    truncated: true,
  },
};
