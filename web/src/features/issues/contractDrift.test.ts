import { expectTypeOf, it } from "vitest";
import type { Thread as WireThread } from "../../generated/Thread";
import type { CommentIssue } from "../../generated/CommentIssue";
import type { ConnectTracker } from "../../generated/ConnectTracker";
import type { CreateIssue } from "../../generated/CreateIssue";
import type { IssueActor as WireActor } from "../../generated/IssueActor";
import type { IssueCandidates as WireCandidates } from "../../generated/IssueCandidates";
import type { IssueComment as WireComment } from "../../generated/IssueComment";
import type { IssueDetail as WireDetail } from "../../generated/IssueDetail";
import type { IssueDraft } from "../../generated/IssueDraft";
import type { IssueKey } from "../../generated/IssueKey";
import type { IssueLabel as WireLabel } from "../../generated/IssueLabel";
import type { IssueLinkedPull } from "../../generated/IssueLinkedPull";
import type { IssueList as WireList } from "../../generated/IssueList";
import type { IssueReaction as WireReaction } from "../../generated/IssueReaction";
import type { IssueReactionCount as WireReactionCount } from "../../generated/IssueReactionCount";
import type { IssueRef as WireRef } from "../../generated/IssueRef";
import type { IssueState as WireState } from "../../generated/IssueState";
import type { IssueSummary as WireSummary } from "../../generated/IssueSummary";
import type { IssueTemplate as WireTemplate } from "../../generated/IssueTemplate";
import type { IssueUpdateInput as WireUpdate } from "../../generated/IssueUpdateInput";
import type { LinkedPullState } from "../../generated/LinkedPullState";
import type { StartIssueThread } from "../../generated/StartIssueThread";
import type { DismissIssueMatch as WireDismissIssueMatch } from "../../generated/DismissIssueMatch";
import type { IssueMatchCandidate as WireMatchCandidate } from "../../generated/IssueMatchCandidate";
import type { IssueMatchConfidence as WireMatchConfidence } from "../../generated/IssueMatchConfidence";
import type { IssueMatchCoverage as WireMatchCoverage } from "../../generated/IssueMatchCoverage";
import type { IssueMatchCoverageStatus as WireMatchCoverageStatus } from "../../generated/IssueMatchCoverageStatus";
import type { IssueMatchResult as WireMatchResult } from "../../generated/IssueMatchResult";
import type { IssueMatchSignal as WireMatchSignal } from "../../generated/IssueMatchSignal";
import type { IssueMatchSignalKind as WireMatchSignalKind } from "../../generated/IssueMatchSignalKind";
import type { TrackerKind as WireTrackerKind } from "../../generated/TrackerKind";
import type { TrackerRow as WireTrackerRow } from "../../generated/TrackerRow";
import type {
  CreateIssueInput, DismissIssueMatch, IssueActor, IssueCandidates, IssueComment, IssueDetail, IssueLabel, IssueList, IssueMatchCandidate, IssueMatchConfidence, IssueMatchCoverage, IssueMatchCoverageStatus, IssueMatchResult, IssueMatchSignal, IssueMatchSignalKind, IssueReaction, IssueReactionCount, IssueRef,
  IssueState, IssueSummary, IssueTarget, IssueTemplate, IssueUpdateInput, LinkedPullRequest, StartThreadInput, StartedThread, ThreadDraft,
  TrackerConnectInput, TrackerKind, TrackerRow,
} from "./contract";

/**
 * The hand-written issue contract (contract.ts) against the types generated from the service. Most shapes must be the same type in
 * both directions; the ones that differ do so on purpose, and each says why below with the exact relation it keeps. A change on
 * either side that moves a relation fails the type check, so a drift is seen here and not at a user's screen.
 */

/** The two types accept each other's values. Optional and `| null` count: `a?: T` and `a?: T | null` are not the same. */
type Same<A, B> = [A] extends [B] ? ([B] extends [A] ? true : false) : false;
/** Everything of `A` is accepted as a `B`, and not the other way. */
type Narrower<A, B> = [A] extends [B] ? ([B] extends [A] ? false : true) : false;
/** The fields of `A` that `B` does not have. */
type Extra<A, B> = Exclude<keyof A, keyof B>;
const is = <T extends true>(): T => undefined as unknown as T;

it("keeps every shape the service sends the same type in the hand contract", () => {
  expectTypeOf(is<Same<TrackerKind, WireTrackerKind>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<TrackerRow, WireTrackerRow>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueState, WireState>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueActor, WireActor>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueLabel, WireLabel>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueSummary, WireSummary>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueComment, WireComment>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueReactionCount, WireReactionCount>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueReaction, WireReaction>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueTemplate, WireTemplate>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueRef, WireRef>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueTarget, IssueKey>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueCandidates, WireCandidates>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<ThreadDraft, IssueDraft>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueList, WireList>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<StartedThread, WireThread>>()).toEqualTypeOf<true>();
  // The linked pull request is IssueLinkedPull under the client's own name; its state words are the wire's.
  expectTypeOf(is<Same<LinkedPullRequest, IssueLinkedPull>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<LinkedPullRequest["state"], LinkedPullState>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueMatchConfidence, WireMatchConfidence>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueMatchSignalKind, WireMatchSignalKind>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueMatchSignal, WireMatchSignal>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueMatchCandidate, WireMatchCandidate>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueMatchCoverageStatus, WireMatchCoverageStatus>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueMatchCoverage, WireMatchCoverage>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<IssueMatchResult, WireMatchResult>>()).toEqualTypeOf<true>();
  expectTypeOf(is<Same<DismissIssueMatch, WireDismissIssueMatch>>()).toEqualTypeOf<true>();
});

it("lists the differences that are on purpose, each with the relation it keeps", () => {
  // IssueDetail.states: the client keeps only well-formed entries and turns a wire `null` into an absent field
  // (`readDetail` in edit.ts), so the hand type does not carry `null`. Everything the hand type holds is a wire value.
  expectTypeOf(is<Narrower<IssueDetail, WireDetail>>()).toEqualTypeOf<true>();
  expectTypeOf<IssueDetail["states"]>().toEqualTypeOf<IssueState[] | undefined>();
  expectTypeOf<WireDetail["states"]>().toEqualTypeOf<WireState[] | null | undefined>();
  expectTypeOf(is<Same<Omit<IssueDetail, "states">, Omit<WireDetail, "states">>>()).toEqualTypeOf<true>();

  // IssueUpdateInput: the client builds the body from the issue it names plus these fields, so the hand type has no
  // tracker, scope or key and no `null` (an absent field is "do not write"); the wire type carries both.
  expectTypeOf<Extra<WireUpdate, IssueUpdateInput>>().toEqualTypeOf<"tracker" | "scope" | "key">();
  expectTypeOf<Narrower<IssueUpdateInput, WireUpdate>>().toEqualTypeOf<false>();
  expectTypeOf(is<Narrower<IssueUpdateInput & IssueTarget, WireUpdate>>()).toEqualTypeOf<true>();

  // CreateIssueInput: `labels` and `assignees` may be left out by the caller and the client sends `[]`; `template` is a plain
  // string, never `null`, because the field is left out of the body when there is none.
  expectTypeOf<Extra<CreateIssue, CreateIssueInput>>().toEqualTypeOf<never>();
  expectTypeOf<CreateIssueInput["labels"]>().toEqualTypeOf<string[] | undefined>();
  expectTypeOf<CreateIssue["labels"]>().toEqualTypeOf<string[]>();
  expectTypeOf(is<Same<Required<Pick<CreateIssueInput, "tracker" | "scope" | "title">>, Pick<CreateIssue, "tracker" | "scope" | "title">>>()).toEqualTypeOf<true>();

  // TrackerConnectInput: the hand type has no `null` (an absent field is "not given"); everything it holds is a wire value.
  expectTypeOf(is<Narrower<TrackerConnectInput, ConnectTracker>>()).toEqualTypeOf<true>();

  // StartThreadInput: the issue is named by the call's other argument, so the hand type holds only the body's own two fields.
  expectTypeOf(is<Same<StartThreadInput, Omit<StartIssueThread, keyof IssueKey>>>()).toEqualTypeOf<true>();

  // A comment write has no hand shape: `comment(issue, body)` takes the two parts and builds the wire body.
  expectTypeOf<keyof CommentIssue>().toEqualTypeOf<"tracker" | "scope" | "key" | "body">();
});
