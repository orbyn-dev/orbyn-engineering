import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../../api/types";
import type { CapacityState } from "../../../../../generated/CapacityState";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { LiveCapacity } from "../LiveCapacity";

const project = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;

const makeState = (over: Partial<CapacityState> = {}): CapacityState => ({
  project: "p-app",
  waiting: 3,
  limit: 8,
  sampling: "off",
  pause_enabled: false,
  settings_saved: true,
  picked: [],
  plan: [],
  held: [],
  ...over,
});

describe("LiveSettings save error visibility and focus recovery (UX-497, UX-498)", () => {
  let saveHandler: () => Promise<Response>;

  beforeEach(() => {
    useConnection.setState({ crewPreview: true });
    useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
    saveHandler = () => Promise.resolve(new Response(JSON.stringify({ code: "person_required", message: "Only a person can change this." }), { status: 403 }));
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string, init?: RequestInit) => {
        if (init?.method === "POST") return saveHandler();
        if (String(input).includes("/api/crew/capacity")) return new Response(JSON.stringify(makeState()), { status: 200 });
        return new Response(null, { status: 404 });
      }),
    );
  });

  it("reveals the alert near Save, focuses Try again across repeat failures, and returns focus on retry success", async () => {
    const user = userEvent.setup();
    const scrollSpy = vi.fn();
    Element.prototype.scrollIntoView = scrollSpy;
    let finish!: (response: Response) => void;
    saveHandler = () => new Promise<Response>((resolve) => { finish = resolve; });

    render(<LiveCapacity view="settings" />);
    await user.click(await screen.findByRole("button", { name: "Change the limit" }));
    await user.click(screen.getByRole("button", { name: "One change more" }));
    await user.click(screen.getByRole("switch", { name: "Pause new Low-priority starts" }));
    await user.click(screen.getByRole("radio", { name: "Review a sample" }));

    const save = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    save.focus();
    await user.keyboard("{Enter}");
    expect(save).toBeDisabled();
    save.disabled = false;
    save.blur();
    save.disabled = true;
    expect(document.activeElement).toBe(document.body);

    await act(async () => {
      finish(new Response(JSON.stringify({ code: "person_required", message: "Only a person can change this." }), { status: 403 }));
    });
    const alert = await screen.findByRole("alert");
    const retry = screen.getByRole("button", { name: "Try again" });
    expect(retry).toHaveFocus();
    expect(scrollSpy).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
    // Alert sits directly above the editor footer (after the editor rows) so narrow scrollports keep it visible.
    const coverage = screen.getByRole("link", { name: "Coverage" });
    expect(coverage.compareDocumentPosition(alert) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(alert.compareDocumentPosition(save) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    // Draft values survive the refusal.
    expect(screen.getByRole("spinbutton", { name: "How many changes you can review" })).toHaveAttribute("aria-valuenow", "9");
    expect(screen.getByRole("switch", { name: "Pause new Low-priority starts" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "Review a sample" })).toBeChecked();

    // Repeat failure re-focuses Try again; subsequent success returns focus to Change the limit.
    saveHandler = () => Promise.resolve(new Response(JSON.stringify({ code: "person_required", message: "Only a person can change this." }), { status: 403 }));
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus());
    saveHandler = () => Promise.resolve(new Response(JSON.stringify(makeState({ limit: 9, pause_enabled: true, sampling: "one_in_four" })), { status: 200 }));
    await user.keyboard("{Enter}");
    expect(await screen.findByText("9 changes")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Change the limit" })).toHaveFocus();
  });

  it("preserves deliberate focus and scroll position when the user navigates elsewhere during Save", async () => {
    const user = userEvent.setup();
    const scrollSpy = vi.fn();
    Element.prototype.scrollIntoView = scrollSpy;
    let finish!: (response: Response) => void;
    saveHandler = () => new Promise<Response>((resolve) => { finish = resolve; });

    render(<LiveCapacity view="settings" />);
    await user.click(await screen.findByRole("button", { name: "Change the limit" }));
    const save = screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
    save.focus();
    await user.keyboard("{Enter}");
    const coverage = screen.getByRole("link", { name: "Coverage" });
    coverage.focus();
    expect(coverage).toHaveFocus();

    await act(async () => {
      finish(new Response(JSON.stringify({ code: "person_required", message: "Only a person can change this." }), { status: 403 }));
    });
    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(coverage).toHaveFocus();
    expect(scrollSpy).not.toHaveBeenCalled();
  });
});
