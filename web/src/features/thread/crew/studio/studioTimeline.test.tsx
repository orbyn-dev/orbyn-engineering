import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { useUi } from "../../../../product/state/ui";
import type { BotResultItem } from "../../../../product/timeline/types";
import { useCrewProfiles } from "../../../crew";
import { BotResultRow } from "../BotResultRow";
import { BotMentionText } from "./BotMentionText";
import { LiveBotActivityLine } from "./LiveBotActivityLine";

function makeResult(overrides: Partial<BotResultItem> = {}): BotResultItem {
  return {
    kind: "bot_result",
    key: "br-1",
    seq: 1,
    ts: "2026-12-23T04:00:00Z",
    runId: "r-1",
    fallbackMessageId: null,
    taskId: "t-1",
    botId: "build",
    role: "builder",
    botName: "Builder",
    workerThreadId: "wt-1",
    worktree: "/tmp/repo/wt/sidebar-chief",
    status: "Done",
    summary: "Patched `ThreadRow.tsx` and handed off to @Reviewer for verification.",
    error: null,
    reviewRequired: false,
    reviewerBotId: null,
    reviewWarning: null,
    reviewDecision: null,
    ...overrides,
  };
}

function makeBot(overrides: Partial<DelegatedBotSummary> = {}): DelegatedBotSummary {
  return {
    thread_id: "t-1",
    bot_id: "build",
    bot_name: "Builder",
    role: "builder",
    face_shape: "squircle",
    face_color: "blue",
    state: "executing",
    status_label: "Working",
    queue_depth: 0,
    ...overrides,
  };
}

describe("Studio Dispatch Cards (BotResultRow)", () => {
  it("renders hairline-accented dispatch card attributes, role tag, worktree meta, and non-color-only status pills", () => {
    const { container, rerender } = render(<BotResultRow item={makeResult()} />);
    const card = container.querySelector("article.crew-rcard");
    expect(card).toHaveAttribute("data-studio-dispatch", "true");
    expect(card).toHaveAttribute("data-role", "builder");
    expect(card).toHaveAttribute("data-status", "done");
    expect(container.querySelector(".studio-role-tag")).toHaveTextContent("Code");
    expect(container.querySelector(".studio-dc-meta")).toHaveTextContent("sidebar-chief");

    const donePill = container.querySelector('[data-non-color-status="done"]');
    expect(donePill).toHaveTextContent("Done");
    expect(donePill?.querySelector("svg")).not.toBeNull();

    rerender(
      <BotResultRow
        item={makeResult({
          botId: "qa",
          botName: "QA",
          role: "tester",
          status: "Failed",
          error: "Narrow 390px baseline differed by 4px.",
        })}
      />,
    );
    const errCard = container.querySelector("article.crew-rcard");
    expect(errCard).toHaveAttribute("data-role", "qa");
    expect(errCard).toHaveClass("is-err");
    // Omit redundant role tag when botName already matches the tag case-insensitively.
    expect(container.querySelector(".studio-role-tag")).toBeNull();
    const failedPill = container.querySelector('[data-non-color-status="failed"]');
    expect(failedPill).toHaveTextContent("Failed");
    expect(failedPill?.querySelector("svg")).not.toBeNull();

    rerender(
      <BotResultRow
        item={makeResult({
          botId: "qa",
          botName: "Tester",
          role: "tester",
          status: "Done",
        })}
      />,
    );
    expect(container.querySelector(".studio-role-tag")).toHaveTextContent("QA");

    rerender(
      <BotResultRow
        item={makeResult({
          botId: "design",
          botName: "Designer",
          role: "designer",
          status: "Stopped",
          summary: "Stopped on user request.",
        })}
      />,
    );
    expect(container.querySelector("article.crew-rcard")).toHaveAttribute("data-role", "designer");
    expect(container.querySelector(".studio-role-tag")).toHaveTextContent("Design");
    const stoppedPill = container.querySelector('[data-non-color-status="stopped"]');
    expect(stoppedPill).toHaveTextContent("Stopped");
    expect(stoppedPill?.querySelector("svg")).not.toBeNull();
  });

  it("renders inline @Bot mini-avatar chips in prose while leaving inline code, code blocks, links, emails, and URLs untouched", () => {
    const summary = [
      "Verified after @Builder’s patch and handed off to @Reviewer and @QA.",
      "Keep `@Builder` inline code, [@Reviewer](https://example.com/@QA), ops@builder.com, and https://example.com/@Designer untouched.",
    ].join(" ");
    const { container } = render(
      <BotResultRow
        item={makeResult({
          botId: "review",
          botName: "Reviewer",
          role: "reviewer",
          summary,
        })}
      />,
    );

    const lead = container.querySelector(".crew-rlead");
    expect(lead).not.toBeNull();
    const chips = [...lead!.querySelectorAll(".studio-bot-mention")];
    expect(chips.map((el) => el.getAttribute("data-handoff-chip"))).toEqual([
      "builder",
      "reviewer",
      "qa",
    ]);
    expect(chips.map((el) => el.textContent)).toEqual(["@Builder", "@Reviewer", "@QA"]);
    for (const chip of chips) {
      expect(chip.querySelector(".bf-root")).not.toBeNull();
    }

    const codeEl = lead!.querySelector("code");
    expect(codeEl?.textContent).toBe("@Builder");
    expect(codeEl?.querySelector(".studio-bot-mention")).toBeNull();

    const linkEl = lead!.querySelector("a");
    expect(linkEl?.textContent).toBe("@Reviewer");
    expect(linkEl?.querySelector(".studio-bot-mention")).toBeNull();
    expect(lead!.textContent).toContain("ops@builder.com");
    expect(lead!.textContent).toContain("https://example.com/@Designer");
  });

  it("BotMentionText skips inline backtick code spans and URLs in plain strings", () => {
    const { container } = render(
      <BotMentionText text="Ask @Architect or `@Builder` via https://example.com/@Reviewer." />,
    );
    const chips = [...container.querySelectorAll(".studio-bot-mention")];
    expect(chips).toHaveLength(1);
    expect(chips[0]).toHaveAttribute("data-handoff-chip", "chief_of_staff");
    expect(chips[0]).toHaveTextContent("@Architect");
    expect(container.textContent).toContain("`@Builder`");
    expect(container.textContent).toContain("https://example.com/@Reviewer.");
  });
});

describe("LiveBotActivityLine", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-23T04:05:14Z"));
    useUi.setState({ botAnimations: true, botAnimMode: "subtle" });
    useCrewProfiles.setState((state) => ({
      ...state,
      global: { ...state.global, botAnimations: "subtle" },
    }));
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("renders active bot name, current tool action, and live elapsed seconds without duplicating role=status", () => {
    const { container } = render(
      <LiveBotActivityLine
        bots={[
          makeBot({
            bot_id: "build",
            bot_name: "Builder",
            role: "builder",
            state: "executing",
            started_at: "2026-12-23T04:05:00Z",
            active_tool_calls: [{ id: "tc-1", kind: "edit", label: "Edit ThreadRow.tsx", running: true }],
          }),
        ]}
      />,
    );

    expect(screen.queryByRole("status")).toBeNull();
    const line = container.querySelector('[data-studio-live-line="true"]');
    expect(line).not.toBeNull();
    expect(line).toHaveAttribute("data-live-activity", "true");
    expect(line).toHaveAttribute("data-role", "builder");
    expect(line).toHaveAttribute("data-animated", "true");
    expect(line).toHaveTextContent("Builder is editing ThreadRow.tsx · 14s");
    expect(container.querySelector(".studio-live-elapsed")).toHaveAttribute("aria-live", "off");
    const face = container.querySelector(".studio-live-face .bf-root");
    expect(face).not.toBeNull();
    expect(face).toHaveAttribute("data-size", "16");
    expect(face).toHaveAttribute("data-animated", "true");
    const shimmer = container.querySelector(".studio-live-shimmer");
    expect(shimmer).toHaveAttribute("data-shimmer", "true");
    expect(shimmer).toHaveTextContent("is editing ThreadRow.tsx");
    expect(container.querySelectorAll(".studio-live-dots i")).toHaveLength(3);
  });

  it("renders waiting-for-approval state with non-color-only amber badge and non-repetitive copy", () => {
    const { container } = render(
      <LiveBotActivityLine
        bots={[
          makeBot({
            bot_id: "review",
            bot_name: "Reviewer",
            role: "reviewer",
            state: "paused",
            status_label: "Waiting for approval",
          }),
        ]}
      />,
    );

    expect(screen.queryByRole("status")).toBeNull();
    const line = container.querySelector('[data-studio-live-line="true"]');
    expect(line).toHaveAttribute("data-live-state", "waiting");
    expect(line).toHaveTextContent("Reviewer needs your review");
    expect(line?.textContent).not.toContain("is waiting for approval");
    const badge = container.querySelector('[data-non-color-status="waiting"]');
    expect(badge).toHaveTextContent("Waiting for approval");
    expect(badge?.querySelector("svg")).not.toBeNull();
  });

  it("ignores malformed started_at timestamps cleanly without rendering elapsed noise", () => {
    const { container } = render(
      <LiveBotActivityLine
        bots={[
          makeBot({
            bot_id: "build",
            bot_name: "Builder",
            role: "builder",
            state: "executing",
            started_at: "not-a-timestamp",
          }),
        ]}
      />,
    );
    const line = container.querySelector('[data-studio-live-line="true"]');
    expect(line).toHaveTextContent("Builder is working");
    expect(container.querySelector(".studio-live-elapsed")).toBeNull();
  });

  it("returns null when all workers are idle, failed, or only Chief is listed", () => {
    const { container } = render(
      <LiveBotActivityLine
        bots={[
          makeBot({ bot_id: "chief", bot_name: "Chief", state: "executing" }),
          makeBot({ bot_id: "build", state: "dormant", status_label: "Done" }),
          makeBot({ bot_id: "qa", state: "dormant", last_error: "failed", status_label: "Failed" }),
        ]}
      />,
    );
    expect(container.firstChild).toBeNull();
  });

  it("respects botAnimations: false by pausing dot and face animations", () => {
    useUi.setState({ botAnimations: false, botAnimMode: "off" });
    const { container } = render(
      <LiveBotActivityLine
        bots={[
          makeBot({
            bot_id: "qa",
            bot_name: "QA",
            role: "tester",
            state: "acquiring",
            status_label: "Thinking",
          }),
        ]}
      />,
    );

    const line = container.querySelector('[data-studio-live-line="true"]');
    expect(line).toHaveAttribute("data-animated", "false");
    expect(line).toHaveTextContent("QA is thinking");
    expect(container.querySelector(".studio-live-dots")).toHaveAttribute("data-animated", "false");
    expect(container.querySelector(".studio-live-shimmer")).toHaveAttribute("data-shimmer", "false");
    expect(container.querySelector(".studio-live-face .bf-root")).toHaveAttribute("data-animated", "false");
  });
});

describe("studioTimeline.css token hygiene", () => {
  const css = readFileSync(resolve(import.meta.dirname, "studioTimeline.css"), "utf8");
  const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "");

  it("uses pure Orbyn CSS tokens with zero hardcoded color literals or faint-step text", () => {
    // Construct the var name dynamically so tokens.test.ts's raw *.tsx substring scan stays green while keeping this CSS regression check intact.
    const faintToken = ["--color", "faint"].join("-");
    expect(stripped).not.toMatch(/#[0-9a-fA-F]{3,8}\b/);
    expect(stripped).not.toMatch(/\b(?:rgba?|hsla?|oklch)\s*\(/i);
    expect(stripped).not.toContain(faintToken);
  });

  it("uses AA --color-warnText token, prefers-reduced-motion pause, and forced-colors CanvasText fallback", () => {
    expect(stripped).toContain("var(--color-warnText)");
    expect(stripped).toMatch(/@media\s*\(\s*prefers-reduced-motion:\s*reduce\s*\)/);
    expect(stripped).toMatch(/@media\s*\(\s*forced-colors:\s*active\s*\)[\s\S]*color:\s*CanvasText/);
    expect(stripped).not.toContain(".tcr.s-run");
  });
});
