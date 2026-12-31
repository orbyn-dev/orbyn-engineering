import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock, issueFixtures } from "../../../../mock/issues";
import { ApiFailure } from "../../../api/client";
import type { Project, Thread } from "../../../api/types";
import { QueueScope } from "../../../lib/useQueueReturn";
import { useWorkspace } from "../../../product/state/workspace";
import { setIssuesApi } from "../api";
import type { IssueDetail as Detail, IssueMatchResult } from "../contract";
import { IssueDetail } from "../detail/IssueDetail";
import { StartThreadDialog } from "../linking/StartThreadDialog";
import { resetIssueLinks } from "../model/links";

const project = { id: "p1", name: "orbyn-engineering", path: "/work/orbyn" } as Project;
const thread1 = { id: "thread-1", project_id: "p1", title: "Investigate 409", engine: "claude", model: null, cwd: "/", worktree: null, skill_profile: null, active_run: null, last_run_state: null, created_at: "2026-12-01T00:00:00Z", updated_at: "2026-12-10T00:00:00Z" } as Thread;

function deferred<T>() {
  let resolve!: (v: T) => void, reject!: (e?: unknown) => void;
  return { promise: new Promise<T>((res, rej) => { resolve = res; reject = rej; }), resolve, reject };
}
const settle = (fn: () => void) => act(async () => { fn(); await Promise.resolve(); });
const enter = async (user: ReturnType<typeof userEvent.setup>, el: HTMLElement) => { el.focus(); await user.keyboard("{Enter}"); };

const resultOf = (source: Detail, indices: number[], overrides: Partial<IssueMatchResult> = {}): IssueMatchResult => ({
  source: { tracker: source.tracker, scope: source.scope, key: source.key },
  source_updated_at: source.updated_at,
  checked_at: "2026-12-12T00:00:00Z",
  candidates: indices.map((i) => ({ issue: issueFixtures()[i]!, confidence: i === 1 ? "high" : "medium", score: 80 - i * 10, reasons: [{ kind: "lexical", label: "Similar wording", evidence: issueFixtures()[i]!.key }], conflicts: [], linked_threads: i === 1 ? ["thread-1"] : [] })),
  dismissed_count: 0,
  missing_details: [],
  coverage: { status: "complete", candidates_examined: 6, failed: [], note: null },
  ...overrides,
});

const dismissBtns = (scope: HTMLElement) => within(scope).getAllByRole("button", { name: /^Dismiss/ });
const setupSource = async () => { const mock = createIssuesMock(); return { mock, source: await mock.get(issueFixtures()[0]!), user: userEvent.setup() }; };
const closeAndExpectOpener = async (dialog: HTMLElement, opener: HTMLElement) => { fireEvent(dialog, new Event("cancel", { cancelable: true })); await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull()); expect(opener).toHaveFocus(); };

async function openHost(host: "detail" | "dialog", user: ReturnType<typeof userEvent.setup>, issue: Detail) {
  if (host === "detail") {
    render(<QueueScope><IssueDetail tracker="github" scope="orbyn-dev/orbyn-engineering" issueKey="412" /></QueueScope>);
    return { group: await screen.findByRole("group", { name: "Related investigations" }), opener: null, dialog: null, box: null };
  }
  function Host() {
    const [open, setOpen] = useState(false);
    return <div><button type="button" onClick={() => setOpen(true)}>Start a thread</button>{open ? <StartThreadDialog issue={issue} onClose={() => setOpen(false)} /> : null}</div>;
  }
  render(<Host />);
  const opener = screen.getByRole("button", { name: "Start a thread" });
  await enter(user, opener);
  const dialog = await screen.findByRole("dialog", { name: `Start a thread from ${issue.display_key}` });
  const box = within(dialog).getByRole("textbox", { name: "First message" }) as HTMLTextAreaElement;
  await waitFor(() => expect(box).not.toHaveAttribute("readonly"));
  await user.clear(box);
  await user.type(box, "Retained draft text");
  return { group: within(dialog).getByRole("group", { name: "Related investigations" }), opener, dialog, box };
}

const btn = (scope: HTMLElement, name: string | RegExp) => within(scope).getByRole("button", { name });
beforeEach(() => { resetIssueLinks(); window.location.hash = "#/issues/github/orbyn-dev%2Forbyn-engineering/412"; useWorkspace.setState({ projects: { data: [project], error: null, loading: false }, threads: { "thread-1": thread1 } }); });
afterEach(() => { setIssuesApi(null); vi.restoreAllMocks(); });

it.each(["detail", "dialog"] as const)("UX-714: busy check, partial/empty results, refresh, stale, retry, hidden section, Escape in %s", async (host) => {
  const { mock, source, user } = await setupSource();
  const d1 = deferred<IssueMatchResult>(), d2 = deferred<IssueMatchResult>(), dFail = deferred<IssueMatchResult>(), dOk = deferred<IssueMatchResult>(), dHide = deferred<IssueMatchResult | null>();
  let call = 0;
  const matches = vi.fn(() => [d1.promise, d2.promise, Promise.resolve(resultOf(source, [1], { source_updated_at: "stale" })), dFail.promise, dOk.promise, dHide.promise][call++]!);
  setIssuesApi({ ...mock, matches });
  const { group, opener, dialog, box } = await openHost(host, user, source);

  await enter(user, btn(group, "Check related investigations"));
  const busy = btn(group, "Checking…");
  expect(busy).toHaveFocus();
  expect(busy).toHaveAttribute("aria-disabled", "true");
  expect(busy).toHaveAttribute("aria-busy", "true");
  expect(within(group).getByRole("status")).toHaveTextContent("Checking related investigations…");
  await user.keyboard("{Enter}");
  await user.keyboard(" ");
  await user.click(busy);
  expect(matches).toHaveBeenCalledTimes(1);

  await settle(() => d1.resolve(resultOf(source, [1], { coverage: { status: "partial", candidates_examined: 4, failed: [], note: "Partial check." } })));
  expect(btn(group, "Refresh matches")).toHaveFocus();
  expect(within(group).getByRole("status")).toHaveTextContent(/Partial check:/);
  await user.tab();
  expect(within(group).getByRole("link", { name: /Open thread/ })).toHaveFocus();

  await enter(user, btn(group, "Refresh matches"));
  expect(btn(group, "Checking…")).toHaveFocus();
  await settle(() => d2.resolve(resultOf(source, [])));
  expect(btn(group, "Refresh matches")).toHaveFocus();
  expect(within(group).getByRole("status")).toHaveTextContent(/No likely related investigations found/);

  await enter(user, btn(group, "Refresh matches"));
  expect(await within(group).findByRole("alert")).toHaveTextContent(/changed on the tracker/);
  expect(btn(group, "Check related investigations")).toHaveFocus();
  await user.tab();
  expect(btn(group, "Retry")).toHaveFocus();

  await user.keyboard("{Enter}");
  expect(btn(group, "Checking…")).toHaveFocus();
  await settle(() => dFail.reject(new ApiFailure("bad_gateway", "Upstream down", 502)));
  expect(btn(group, "Retry")).toHaveFocus();

  await user.keyboard("{Enter}");
  expect(btn(group, "Checking…")).toHaveFocus();
  await settle(() => dOk.resolve(resultOf(source, [1])));
  expect(btn(group, "Refresh matches")).toHaveFocus();

  await user.keyboard("{Enter}");
  await settle(() => dHide.reject(new ApiFailure("not_found", "issue_matching not found", 404)));
  expect(screen.queryByRole("group", { name: "Related investigations" })).toBeNull();
  if (dialog && box && opener) {
    expect(within(dialog).getByRole("checkbox", { name: "Investigation brief" })).toHaveFocus();
    await user.tab();
    expect(box).toHaveFocus();
    expect(box.value).toBe("Retained draft text");
    await closeAndExpectOpener(dialog, opener);
  } else expect(screen.getByRole("button", { name: "Link to a thread…" })).toHaveFocus();
});

it("UX-714/715: respects deliberate focus moves (Tab, pointerdown away, blur, OS blur) during check and dismiss", async () => {
  const { mock, source, user } = await setupSource();
  const dDismiss1 = deferred<void>(), dDismiss2 = deferred<void>(), dRetry = deferred<IssueMatchResult>(), dHide = deferred<IssueMatchResult | null>();
  let checkCalls = 0, dismissCalls = 0;
  setIssuesApi({ ...mock, matches: vi.fn(() => [() => Promise.resolve(resultOf(source, [1, 2])), () => Promise.reject(new ApiFailure("bad_gateway", "Down", 502)), () => dRetry.promise, () => dHide.promise][checkCalls++]!()), dismissMatch: vi.fn(() => (++dismissCalls === 1 ? dDismiss1.promise : dDismiss2.promise)) });
  const { dialog, box, group } = await openHost("dialog", user, source);

  await enter(user, btn(group, "Check related investigations"));
  await within(group).findByText(/#409/);
  await enter(user, dismissBtns(group)[0]!);
  box!.focus();
  await settle(() => dDismiss1.resolve());
  expect(box).toHaveFocus();

  await enter(user, btn(group, "Dismiss"));
  act(() => { fireEvent.pointerDown(dialog!.querySelector(".iss-start-issue")!, { button: 0, pointerType: "mouse", isPrimary: true }); btn(group, "Dismissing…").blur(); });
  expect(document.activeElement).toBe(document.body);
  await settle(() => dDismiss2.resolve());
  expect(btn(group, "Refresh matches")).not.toHaveFocus();

  await enter(user, btn(group, "Refresh matches"));
  await enter(user, await within(group).findByRole("button", { name: "Retry" }));
  act(() => { window.dispatchEvent(new Event("blur")); });
  await settle(() => dRetry.reject(new ApiFailure("bad_gateway", "Down", 502)));
  expect(btn(group, "Retry")).not.toHaveFocus();

  await enter(user, btn(group, "Retry"));
  await act(async () => { btn(group, "Checking…").blur(); await Promise.resolve(); });
  expect(document.activeElement).toBe(document.body);
  await settle(() => dHide.resolve(null));
  expect(screen.queryByRole("group", { name: "Related investigations" })).toBeNull();
  expect(within(dialog!).getByRole("checkbox", { name: "Investigation brief" })).not.toHaveFocus();
});

it.each(["detail", "dialog"] as const)("UX-715: dismisses first, middle, last visible, and sole matches in %s", async (host) => {
  const { mock, source, user } = await setupSource();
  const gates = [deferred<void>(), deferred<void>(), deferred<void>(), deferred<void>()];
  let dCall = 0;
  const dismissMatch = vi.fn(() => gates[dCall++]!.promise);
  setIssuesApi({ ...mock, matches: vi.fn(async () => resultOf(source, [1, 2, 3, 4])), dismissMatch });
  const { group, opener, dialog } = await openHost(host, user, source);
  await enter(user, btn(group, "Check related investigations"));
  await within(group).findByText(/#409/);

  await enter(user, dismissBtns(group)[0]!);
  const dismissing = btn(group, "Dismissing…");
  expect(dismissing).toHaveFocus();
  expect(btn(group, "Refresh matches")).toHaveAttribute("aria-disabled", "true");
  await user.keyboard("{Enter}");
  await user.click(dismissing);
  expect(dismissMatch).toHaveBeenCalledTimes(1);
  await settle(() => gates[0]!.resolve());
  expect(dismissBtns(group)[0]).toHaveFocus();

  await enter(user, dismissBtns(group)[1]!);
  await settle(() => gates[1]!.resolve());
  expect(dismissBtns(group)[1]).toHaveFocus();

  await enter(user, dismissBtns(group)[1]!);
  await settle(() => gates[2]!.resolve());
  expect(dismissBtns(group)[0]).toHaveFocus();

  await user.keyboard("{Enter}");
  await settle(() => gates[3]!.resolve());
  expect(btn(group, "Refresh matches")).toHaveFocus();
  if (dialog && opener) {
    await user.tab();
    expect(within(dialog).getByRole("checkbox", { name: "Investigation brief" })).toHaveFocus();
    await closeAndExpectOpener(dialog, opener);
  } else { await user.tab({ shift: true }); expect(screen.getByRole("button", { name: "Link to a thread…" })).toHaveFocus(); }
});

it("UX-715: handles 503 row retention, 403/404 Retry focus, and keeps 401 global sign-in separate", async () => {
  const { mock, source, user } = await setupSource();
  const d503 = deferred<void>(), d403 = deferred<void>(), d404 = deferred<void>(), d401 = deferred<void>();
  let dCall = 0;
  setIssuesApi({ ...mock, matches: vi.fn(async () => resultOf(source, [1, 2])), dismissMatch: vi.fn(() => [d503, d403, d404, d401][dCall++]!.promise) });
  const { dialog, group } = await openHost("dialog", user, source);
  await enter(user, btn(group, "Check related investigations"));
  await within(group).findByText(/#409/);
  const first = dismissBtns(group)[0]!;
  await enter(user, first);
  await settle(() => d503.reject(new ApiFailure("unavailable", "Tracker overloaded", 503)));
  expect(within(group).getByRole("alert")).toHaveTextContent(/Couldn’t dismiss match\. Tracker overloaded/);
  expect(first).toHaveFocus();
  await user.tab({ shift: true });
  expect(within(group).getAllByRole("link", { name: "Open issue" })[0]).toHaveFocus();

  await enter(user, first);
  await settle(() => d403.reject(new ApiFailure("forbidden", "Access denied", 403)));
  expect(btn(group, "Retry")).toHaveFocus();
  await user.tab({ shift: true });
  expect(btn(group, "Check related investigations")).toHaveFocus();

  await user.keyboard("{Enter}");
  await within(group).findByText(/#409/);
  await enter(user, dismissBtns(group)[0]!);
  await settle(() => d404.reject(new ApiFailure("not_found", "Missing", 404)));
  expect(btn(group, "Retry")).toHaveFocus();

  fireEvent(dialog!, new Event("cancel", { cancelable: true }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  function SignInShell() {
    const [signedIn, setSignedIn] = useState(true);
    return signedIn ? <div><button type="button" onClick={() => setSignedIn(false)}>Trigger 401</button><StartThreadDialog issue={source} onClose={() => undefined} /></div> : <input aria-label="Access key" autoFocus />;
  }
  render(<SignInShell />);
  const dGroup = screen.getByRole("group", { name: "Related investigations" });
  await enter(user, btn(dGroup, "Check related investigations"));
  await within(dGroup).findByText(/#409/);
  await enter(user, dismissBtns(dGroup)[0]!);
  await user.click(screen.getByRole("button", { name: "Trigger 401" }));
  const keyInput = screen.getByLabelText("Access key");
  expect(keyInput).toHaveFocus();
  await settle(() => d401.reject(new ApiFailure("unauthorized", "Sign in", 401)));
  expect(keyInput).toHaveFocus();
});
