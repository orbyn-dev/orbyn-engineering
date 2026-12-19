import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import type { CrewReviewConsentAnswer } from "../../../../generated/CrewReviewConsentAnswer";
import type { FlowReviewConsent } from "../../../../generated/FlowReviewConsent";
import type { FlowTaskDetail } from "../../../../generated/FlowTaskDetail";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { CrewTaskDetailDrawer } from "../../home/CrewTaskDetailDrawer";
import { taskDetail } from "../../runpage/fixture";
import { flowApi } from "./api";
import { ReviewConsent, ReviewConsents } from "./ReviewConsent";

let seq = 0;

function makeConsent(over: Partial<FlowReviewConsent> = {}): FlowReviewConsent {
  const n = ++seq;
  return {
    id: `consent-req-${n}`, task: `task-consent-${n}`, lane: "security",
    commit: "a41c9e2c0ffee0123456789abcdef0123456789a", round: 1, engine: "claude",
    model: "Opus 5.5", state: "waiting", expires_unix: 4102444800, can_answer: true, ...over,
  };
}

function makeAnswer(consent: FlowReviewConsent, over: Partial<CrewReviewConsentAnswer> = {}): CrewReviewConsentAnswer {
  return { task: consent.task, subject: consent.task, request: consent.id, state: "running", started: true, ...over };
}

function makeDrawerDetail(over: Partial<FlowTaskDetail> = {}): FlowTaskDetail {
  const base = taskDetail();
  return {
    ...base,
    row: { ...base.row, id: "task-consent-drawer", name: "Harden auth redirect", state: "passed", cells: [{ stage: "security", state: "needs_you" }] },
    lanes: [],
    review_consents: [makeConsent({ id: "consent-drawer-1", task: "task-consent-drawer" })],
    ...over,
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => { resolve = res; });
  return { promise, resolve };
}

beforeEach(() => {
  vi.restoreAllMocks();
  installMockFetch().reset("crew");
  useConnection.setState({ crewPreview: true, remote: false });
});

afterEach(() => vi.restoreAllMocks());

describe("ReviewConsent", () => {
  it("renders only waiting consent prompts with plain status copy and action buttons", () => {
    const waiting = makeConsent({ lane: "security", engine: "claude", model: "Opus 5.5" });
    render(
      <ReviewConsents
        consents={[waiting, makeConsent({ id: "w", state: "wait" }), makeConsent({ id: "a", state: "allowed" }), makeConsent({ id: "e", state: "expired" })]}
        onChanged={vi.fn()}
      />,
    );

    expect(screen.getByRole("region", { name: "Review consent" })).toBeVisible();
    expect(screen.getByText("Security review")).toBeVisible();
    expect(screen.getByText("Waiting on you")).toBeVisible();
    expect(screen.getByText(/claude · Opus 5.5 · Round 1 · Commit a41c9e2/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Allow once" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Wait" })).toBeEnabled();
    expect(screen.getAllByRole("listitem")).toHaveLength(1);
  });

  it("renders nothing when there are no waiting consents", () => {
    const { container } = render(
      <ReviewConsents consents={[makeConsent({ state: "allowed" }), makeConsent({ state: "expired" })]} onChanged={vi.fn()} />,
    );
    expect(container).toBeEmptyDOMElement();
  });

  it("sends choice 'once' on Allow once, blocks double submit while in flight, and notifies onChanged", async () => {
    const user = userEvent.setup();
    const consent = makeConsent();
    const pending = deferred<CrewReviewConsentAnswer>();
    const spy = vi.spyOn(flowApi, "consent").mockReturnValue(pending.promise);
    const onChanged = vi.fn();
    render(<ul><ReviewConsent consent={consent} onChanged={onChanged} /></ul>);

    const allowOnceBtn = screen.getByRole("button", { name: "Allow once" });
    const waitBtn = screen.getByRole("button", { name: "Wait" });
    await user.dblClick(allowOnceBtn);
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy).toHaveBeenCalledWith(consent.task, { request: consent.id, choice: "once" });
    expect(allowOnceBtn).toBeDisabled();
    expect(waitBtn).toBeDisabled();
    expect(onChanged).not.toHaveBeenCalled();

    await act(async () => { pending.resolve(makeAnswer(consent, { task: "review-lane-task", started: true })); });
    expect(onChanged).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("status")).toHaveTextContent("Allowed once. Starting review.");
    expect(allowOnceBtn).toBeDisabled();
    expect(waitBtn).toBeDisabled();
  });

  it("sends choice 'wait' on Wait and refreshes without starting a review", async () => {
    const user = userEvent.setup();
    const consent = makeConsent();
    const spy = vi.spyOn(flowApi, "consent").mockResolvedValue(makeAnswer(consent, { state: "wait", started: false }));
    const onChanged = vi.fn();
    render(<ul><ReviewConsent consent={consent} onChanged={onChanged} /></ul>);

    await user.click(screen.getByRole("button", { name: "Wait" }));
    expect(spy).toHaveBeenCalledTimes(1);
    expect(spy).toHaveBeenCalledWith(consent.task, { request: consent.id, choice: "wait" });
    expect(onChanged).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("status")).toHaveTextContent("Waiting for another engine.");
  });

  it("reports a once answer that did not start as needing the person, not waiting for another engine", async () => {
    const user = userEvent.setup();
    const consent = makeConsent();
    vi.spyOn(flowApi, "consent").mockResolvedValue(makeAnswer(consent, { state: "needs_person", started: false }));
    const onChanged = vi.fn();
    render(<ul><ReviewConsent consent={consent} onChanged={onChanged} /></ul>);

    await user.click(screen.getByRole("button", { name: "Allow once" }));
    expect(onChanged).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("status")).toHaveTextContent("Allowed once, but the review could not start. It needs you.");
    expect(screen.queryByText("Waiting for another engine.")).toBeNull();
    expect(screen.getByRole("button", { name: "Allow once" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Wait" })).toBeDisabled();
  });

  it("surfaces server refusal cleanly without fabricating success or calling onChanged", async () => {
    const user = userEvent.setup();
    const consent = makeConsent();
    vi.spyOn(flowApi, "consent").mockRejectedValue(new ApiFailure("invalid", "this review consent is stale", 400));
    const onChanged = vi.fn();
    render(<ul><ReviewConsent consent={consent} onChanged={onChanged} /></ul>);

    await user.click(screen.getByRole("button", { name: "Allow once" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("this review consent is stale");
    expect(onChanged).not.toHaveBeenCalled();
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("button", { name: "Allow once" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Wait" })).toBeEnabled();
  });

  it("does not apply a stale response after switching to a different consent", async () => {
    const user = userEvent.setup();
    const first = makeConsent();
    const second = makeConsent();
    const pending = deferred<CrewReviewConsentAnswer>();
    vi.spyOn(flowApi, "consent").mockReturnValue(pending.promise);
    const onChanged = vi.fn();
    const view = render(<ul><ReviewConsent consent={first} onChanged={onChanged} /></ul>);

    await user.click(screen.getByRole("button", { name: "Allow once" }));
    view.rerender(<ul><ReviewConsent consent={second} onChanged={onChanged} /></ul>);
    await act(async () => { pending.resolve(makeAnswer(first)); });
    expect(onChanged).not.toHaveBeenCalled();
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("button", { name: "Allow once" })).toBeEnabled();
  });

  it("disables consent actions when remote is true or can_answer is false", () => {
    useConnection.setState({ crewPreview: true, remote: true });
    const first = render(<ul><ReviewConsent consent={makeConsent()} onChanged={vi.fn()} /></ul>);
    expect(screen.getByText("Not available from another computer.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Allow once" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Wait" })).toBeDisabled();
    first.unmount();

    useConnection.setState({ crewPreview: true, remote: false });
    render(<ul><ReviewConsent consent={makeConsent({ can_answer: false })} onChanged={vi.fn()} /></ul>);
    expect(screen.getByText("Waiting for the task to be ready before answering.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Allow once" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Wait" })).toBeDisabled();
  });
});

describe("CrewTaskDetailDrawer review consent", () => {
  it("renders waiting review_consents, surfaces server refusals, submits Allow once, and reloads detail", async () => {
    const user = userEvent.setup();
    const waitingDetail = makeDrawerDetail();
    const allowedDetail = makeDrawerDetail({
      row: { ...waitingDetail.row, cells: [{ stage: "security", state: "running", lanes: 1 }] },
      review_consents: [{ ...waitingDetail.review_consents![0]!, state: "allowed", can_answer: false }],
    });
    let currentDetail = waitingDetail;
    const taskSpy = vi.spyOn(flowApi, "task").mockImplementation(async () => currentDetail);
    const consentSpy = vi.spyOn(flowApi, "consent")
      .mockRejectedValueOnce(new ApiFailure("invalid", "this review consent is stale", 400))
      .mockImplementationOnce(async () => {
        currentDetail = allowedDetail;
        return makeAnswer(waitingDetail.review_consents![0]!, { task: "review-task-1" });
      });
    const onReload = vi.fn();

    render(<CrewTaskDetailDrawer taskId="task-consent-drawer" projectId="p-app" onClose={() => undefined} onReload={onReload} />);
    const dialog = await screen.findByRole("dialog", { name: "Harden auth redirect" });
    const consentRegion = await within(dialog).findByRole("region", { name: "Review consent" });
    expect(within(dialog).getAllByText("Waiting on you").length).toBeGreaterThanOrEqual(2);
    expect(within(consentRegion).getByText("Security review")).toBeVisible();

    await user.click(within(consentRegion).getByRole("button", { name: "Allow once" }));
    expect(await within(consentRegion).findByRole("alert")).toHaveTextContent("this review consent is stale");
    expect(onReload).not.toHaveBeenCalled();

    await user.click(within(consentRegion).getByRole("button", { name: "Allow once" }));
    await waitFor(() => expect(consentSpy).toHaveBeenCalledTimes(2));
    expect(consentSpy).toHaveBeenLastCalledWith("task-consent-drawer", { request: "consent-drawer-1", choice: "once" });
    expect(onReload).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(taskSpy).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(within(dialog).queryByRole("region", { name: "Review consent" })).toBeNull());
  });

  it("submits Wait and reloads task detail when Wait is clicked in CrewTaskDetailDrawer", async () => {
    const user = userEvent.setup();
    const waitingDetail = makeDrawerDetail();
    const waitDetail = makeDrawerDetail({
      review_consents: [{ ...waitingDetail.review_consents![0]!, state: "wait" }],
    });
    let currentDetail = waitingDetail;
    const taskSpy = vi.spyOn(flowApi, "task").mockImplementation(async () => currentDetail);
    const consentSpy = vi.spyOn(flowApi, "consent").mockImplementation(async () => {
      currentDetail = waitDetail;
      return makeAnswer(waitingDetail.review_consents![0]!, { state: "wait", started: false });
    });
    const onReload = vi.fn();

    render(<CrewTaskDetailDrawer taskId="task-consent-drawer" projectId="p-app" onClose={() => undefined} onReload={onReload} />);
    const dialog = await screen.findByRole("dialog", { name: "Harden auth redirect" });
    const consentRegion = await within(dialog).findByRole("region", { name: "Review consent" });

    await user.click(within(consentRegion).getByRole("button", { name: "Wait" }));
    await waitFor(() => expect(consentSpy).toHaveBeenCalledTimes(1));
    expect(consentSpy).toHaveBeenCalledWith("task-consent-drawer", { request: "consent-drawer-1", choice: "wait" });
    expect(onReload).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(taskSpy).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(within(dialog).queryByRole("region", { name: "Review consent" })).toBeNull());
  });

  it("keeps focus in the drawer when an answered consent card unmounts", async () => {
    const user = userEvent.setup();
    const waitingDetail = makeDrawerDetail();
    const allowedDetail = makeDrawerDetail({
      review_consents: [{ ...waitingDetail.review_consents![0]!, state: "allowed", can_answer: false }],
    });
    let currentDetail = waitingDetail;
    vi.spyOn(flowApi, "task").mockImplementation(async () => currentDetail);
    vi.spyOn(flowApi, "consent").mockImplementation(async () => {
      currentDetail = allowedDetail;
      return makeAnswer(waitingDetail.review_consents![0]!, { task: "review-task-1" });
    });

    render(<CrewTaskDetailDrawer taskId="task-consent-drawer" projectId="p-app" onClose={() => undefined} />);
    const dialog = await screen.findByRole("dialog", { name: "Harden auth redirect" });
    const consentRegion = await within(dialog).findByRole("region", { name: "Review consent" });
    const allowOnce = within(consentRegion).getByRole("button", { name: "Allow once" });
    allowOnce.focus();
    await user.click(allowOnce);
    await waitFor(() => expect(within(dialog).queryByRole("region", { name: "Review consent" })).toBeNull());
    expect(within(dialog).getByRole("button", { name: "Close" })).toHaveFocus();
    expect(dialog.contains(document.activeElement)).toBe(true);
  });
});
