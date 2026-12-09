import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ResetAppGroup } from "./ResetAppGroup";

afterEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
  sessionStorage.clear();
});

describe("ResetAppGroup", () => {
  it("opens the confirmation modal showing what will be erased and what is never touched", async () => {
    const user = userEvent.setup();
    render(<ResetAppGroup onAfterReset={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: "Reset app data…" }));

    expect(screen.getByRole("dialog", { name: "Reset all Orbyn app data?" })).toBeInTheDocument();
    expect(screen.getByText("Erased from this computer")).toBeInTheDocument();
    expect(screen.getByText("Never touched")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Close" })).toBeInTheDocument();
    expect(screen.getByLabelText("Type RESET to confirm")).toBeInTheDocument();
  });

  it("keeps Reset app data disabled until exact uppercase RESET is typed", async () => {
    const user = userEvent.setup();
    render(<ResetAppGroup onAfterReset={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: "Reset app data…" }));
    const input = screen.getByLabelText("Type RESET to confirm");
    const submit = screen.getByRole("button", { name: "Reset app data" });

    expect(submit).toBeDisabled();

    await user.type(input, "reset");
    expect(submit).toBeDisabled();

    await user.clear(input);
    await user.type(input, "RESE");
    expect(submit).toBeDisabled();

    await user.type(input, "T");
    expect(submit).toBeEnabled();
  });

  it("posts confirm RESET, clears localStorage and sessionStorage, and invokes onAfterReset", async () => {
    const user = userEvent.setup();
    const fetchMock = vi.fn(async () =>
      new Response(JSON.stringify({ reset: true, preserved_repos: false }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );
    vi.stubGlobal("fetch", fetchMock);
    localStorage.setItem("orbyn:theme", "dark");
    sessionStorage.setItem("orbyn:draft", "hello");
    const onAfterReset = vi.fn();

    render(<ResetAppGroup onAfterReset={onAfterReset} />);

    await user.click(screen.getByRole("button", { name: "Reset app data…" }));
    await user.type(screen.getByLabelText("Type RESET to confirm"), "RESET");
    await user.click(screen.getByRole("button", { name: "Reset app data" }));

    await waitFor(() => expect(onAfterReset).toHaveBeenCalledTimes(1));
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe("/api/settings/reset-app");
    expect(init.method).toBe("POST");
    expect(JSON.parse(String(init.body))).toEqual({ confirm: "RESET" });
    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);
  });

  it("preserves orbyn.token in sessionStorage across reset while wiping localStorage and non-auth sessionStorage keys", async () => {
    const user = userEvent.setup();
    const fetchMock = vi.fn(async () =>
      new Response(JSON.stringify({ reset: true, preserved_repos: false }), {
        status: 200,
        headers: { "content-type": "application/json" },
      }),
    );
    vi.stubGlobal("fetch", fetchMock);
    localStorage.setItem("orbyn:theme", "dark");
    sessionStorage.setItem("orbyn.token", "desktop-session-secret");
    sessionStorage.setItem("orbyn:draft", "hello");
    const onAfterReset = vi.fn();

    render(<ResetAppGroup onAfterReset={onAfterReset} />);

    await user.click(screen.getByRole("button", { name: "Reset app data…" }));
    await user.type(screen.getByLabelText("Type RESET to confirm"), "RESET");
    await user.click(screen.getByRole("button", { name: "Reset app data" }));

    await waitFor(() => expect(onAfterReset).toHaveBeenCalledTimes(1));
    expect(localStorage.length).toBe(0);
    expect(sessionStorage.getItem("orbyn.token")).toBe("desktop-session-secret");
    expect(sessionStorage.getItem("orbyn:draft")).toBeNull();
    expect(sessionStorage.length).toBe(1);
  });

  it("displays an inline alert on API error without clearing storage or calling onAfterReset", async () => {
    const user = userEvent.setup();
    const fetchMock = vi.fn(async () =>
      new Response(JSON.stringify({ code: "internal", message: "Could not reset app data right now." }), {
        status: 500,
        headers: { "content-type": "application/json" },
      }),
    );
    vi.stubGlobal("fetch", fetchMock);
    localStorage.setItem("orbyn:theme", "dark");
    sessionStorage.setItem("orbyn:draft", "hello");
    const onAfterReset = vi.fn();

    render(<ResetAppGroup onAfterReset={onAfterReset} />);

    await user.click(screen.getByRole("button", { name: "Reset app data…" }));
    await user.type(screen.getByLabelText("Type RESET to confirm"), "RESET");
    await user.click(screen.getByRole("button", { name: "Reset app data" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not reset app data right now.");
    expect(onAfterReset).not.toHaveBeenCalled();
    expect(localStorage.getItem("orbyn:theme")).toBe("dark");
    expect(sessionStorage.getItem("orbyn:draft")).toBe("hello");

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });
});
