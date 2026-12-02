// The Route card for a pinned engine that cannot write (Crew Designs frames `acp-status-crew-start-refused` and `-narrow`), drawn from the
// route view the service sends: the refusal's sentence, the engines it considered, and Choose another engine. No mock scenario is needed.
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { CrewRouteView } from "../../../../generated/CrewRouteView";
import type { EngineStatus } from "../../../../generated/EngineStatus";
import { RouteClassCard, routeFrame } from "./RouteCard";
import { pinnedRefusal } from "./RoutePinnedRefused";

const UNMANAGED = "Kiro can’t be gated by Orbyn, so it can’t write.";
const REVIEWER_ONLY = "Codex is reviewer only: Not yet confined for writing work.";

const refusedView = (over: Partial<NonNullable<CrewRouteView["refusal"]>> = {}): CrewRouteView => ({
  task: "task-redirect",
  state: "needs_person",
  rows: [],
  refusal: {
    message: UNMANAGED,
    requested: { engine: "kiro" },
    rejected: [{ engine: "kiro", why: "not_managed", text: UNMANAGED }],
    ...over,
  },
});

describe("the Route card for a pinned engine that cannot write (frame acp-status-crew-start-refused)", () => {
  it("draws the refusal reason, that nothing was started and Choose another engine for a pinned unmanaged engine (frame acp-status-crew-start-refused)", async () => {
    const onChooseEngine = vi.fn();
    const user = userEvent.setup();
    render(<RouteClassCard view={refusedView()} onChooseEngine={onChooseEngine} />);
    const card = screen.getByRole("region", { name: "Route" });
    expect(card).toHaveAttribute("data-frame", "acp-status-crew-start-refused");
    expect(card).toHaveTextContent("Why no engine was pickedNeeds you");
    const alert = within(card).getByRole("alert");
    expect(alert).toHaveTextContent("The pinned engine can’t take this task");
    expect(alert).toHaveTextContent(UNMANAGED);
    expect(alert).toHaveTextContent("Nothing was started. The task keeps its place in Needs you, and Crew does not swap in another engine.");
    expect(within(card).getAllByRole("listitem").map((row) => row.textContent)).toEqual([`kiro${UNMANAGED}`]);
    expect(card).toHaveTextContent("Workers run as you, with your machine’s permissions.");
    await user.click(within(card).getByRole("button", { name: "Choose another engine" }));
    expect(onChooseEngine).toHaveBeenCalledExactlyOnceWith("kiro");
  });

  it("draws the reviewer only sentence of the service for a pinned reviewer-only engine (frame acp-status-crew-start-refused)", () => {
    const view = refusedView({
      message: REVIEWER_ONLY,
      requested: { engine: "codex" },
      rejected: [{ engine: "codex", why: "missing_capability", text: REVIEWER_ONLY }],
    });
    render(<RouteClassCard view={view} onChooseEngine={() => undefined} />);
    expect(within(screen.getByRole("alert")).getByText(REVIEWER_ONLY)).toBeVisible();
    expect(screen.getByRole("button", { name: "Choose another engine" })).toBeVisible();
  });

  it("lists every engine the service considered with its own words, and names no swapped-in engine (frame acp-status-crew-start-refused)", () => {
    const view = refusedView({
      rejected: [
        { engine: "kiro", why: "not_managed", text: UNMANAGED },
        { engine: "cursor", why: "not_signed_in", text: "Cursor isn’t signed in." },
      ],
    });
    render(<RouteClassCard view={view} />);
    expect(within(screen.getByRole("region", { name: "Route" })).getAllByRole("listitem").map((row) => row.textContent)).toEqual([
      `kiro${UNMANAGED}`,
      "cursorCursor isn’t signed in.",
    ]);
    expect(screen.queryByText("Chosen")).toBeNull();
  });

  it("does not draw Choose another engine when the screen has no way to pick one (frame acp-status-crew-start-refused)", () => {
    render(<RouteClassCard view={refusedView()} />);
    expect(screen.getByRole("alert")).toHaveTextContent(UNMANAGED);
    expect(screen.queryByRole("button", { name: "Choose another engine" })).toBeNull();
  });

  it("draws one column that wraps in a narrow window with nothing cut: no two-column grid, the action after the list (frame acp-status-crew-start-refused-narrow)", () => {
    const { container } = render(<RouteClassCard view={refusedView()} onChooseEngine={() => undefined} />);
    expect(container.querySelector(".ap-route-cols")).toBeNull();
    const card = screen.getByRole("region", { name: "Route" });
    expect([...card.children].map((node) => node.className)).toEqual(["ap-route-head", "ap-box ap-box-am", "ap-route-col", "ap-route-acts", "ap-muted"]);
    expect(screen.getByRole("button", { name: "Choose another engine" })).toBeVisible();
  });
});

describe("a refusal that is not a pinned engine that cannot write", () => {
  it("is not this card: a pinned engine refused for a path class, or no pin at all, draws nothing here", () => {
    const pathClass = refusedView({ rejected: [{ engine: "kiro", why: "path_class", text: "Blocked by rule: auth-paths." }] });
    expect(pinnedRefusal(pathClass)).toBeNull();
    const noPin = refusedView({ requested: null });
    expect(pinnedRefusal(noPin)).toBeNull();
    expect(routeFrame(noPin)).toBeNull();
    const { container } = render(<RouteClassCard view={noPin} />);
    expect(container).toBeEmptyDOMElement();
  });
});

describe("the second card, every engine that cannot be gated (frame acp-status-crew-start-refused)", () => {
  const engine = (id: string, name: string, over: { installed?: boolean; managed?: boolean } = {}): EngineStatus =>
    ({ id, name, installed: over.installed ?? true, capabilities: { managed: over.managed ?? false } }) as unknown as EngineStatus;

  it("lists each installed engine whose capabilities say managed is false, in the engines' order, with the router's sentence under its display name (frame acp-status-crew-start-refused)", () => {
    const engines = [
      engine("kiro", "Kiro"), engine("claude", "Claude Code", { managed: true }), engine("droid", "Factory Droid"),
      engine("omp", "Oh My Pi"), engine("mistral-vibe", "Mistral Vibe"), engine("glm", "GLM"), engine("goose", "Goose", { installed: false }),
    ];
    render(<RouteClassCard view={refusedView()} engines={engines} onChooseEngine={() => undefined} />);
    const card = screen.getByRole("region", { name: "Route" });
    const second = within(card).getByRole("heading", { name: "The service’s sentence for each engine that cannot be gated" }).parentElement!;
    expect(within(second).getAllByRole("listitem").map((row) => row.textContent)).toEqual([
      "KiroKiro can’t be gated by Orbyn, so it can’t write.",
      "Factory DroidFactory Droid can’t be gated by Orbyn, so it can’t write.",
      "Oh My PiOh My Pi can’t be gated by Orbyn, so it can’t write.",
      "Mistral VibeMistral Vibe can’t be gated by Orbyn, so it can’t write.",
      "GLMGLM can’t be gated by Orbyn, so it can’t write.",
    ]);
    // After "Every engine considered" and before "Choose another engine".
    const text = card.textContent ?? "";
    expect(text.indexOf("Every engine considered")).toBeLessThan(text.indexOf("The service’s sentence for each engine"));
    expect(card.querySelector(".ap-route-acts")?.previousElementSibling?.textContent).toContain("The service’s sentence");
  });

  it("says why Kimi Code is not in the list, only when it is installed and asks before it acts (frame acp-status-crew-start-refused)", () => {
    const line = "Kimi Code asks before it acts, so it is not refused for a brief that writes.";
    const kiro = engine("kiro", "Kiro");
    const { rerender } = render(<RouteClassCard view={refusedView()} engines={[kiro, engine("kimi", "Kimi Code", { managed: true })]} />);
    expect(screen.getByText(line)).toBeVisible();
    rerender(<RouteClassCard view={refusedView()} engines={[kiro, engine("kimi", "Kimi Code", { installed: false, managed: true })]} />);
    expect(screen.queryByText(line)).toBeNull();
    rerender(<RouteClassCard view={refusedView()} engines={[kiro]} />);
    expect(screen.queryByText(line)).toBeNull();
  });

  it("draws no second card when no engine can be gated badly, or when the engines were not read (frame acp-status-crew-start-refused)", () => {
    const { rerender } = render(<RouteClassCard view={refusedView()} engines={[engine("claude", "Claude Code", { managed: true })]} />);
    expect(screen.queryByText("The service’s sentence for each engine that cannot be gated")).toBeNull();
    rerender(<RouteClassCard view={refusedView()} />);
    expect(screen.queryByText("The service’s sentence for each engine that cannot be gated")).toBeNull();
  });
});
