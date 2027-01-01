import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { runPage, runningRunPage, taskDetail } from "./fixture";
import { RunPage } from "./RunPage";

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

beforeEach(() => {
  useConnection.setState({ remote: false, crewPreview: true });
  useUi.setState({ toasts: [] });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Add check on closed task report (orbyn-designs#894)", () => {
  it("shows Add check on a finished live task, opens one confirmation dialog, saves without re-running, and renders Saved · not run", async () => {
    const user = userEvent.setup();
    let runState = runPage();
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url) === "/api/crew/tasks/task-redirect/checks") {
        const body = JSON.parse(String(init.body));
        const created = {
          id: "chk-saved-1",
          kind: body.kind,
          proves: body.proves,
          does_not_prove: body.does_not_prove ?? null,
          label: body.params.run,
          created_at: "2026-11-07T15:00:00Z",
        };
        runState = runPage({ added_checks: [created] });
        return answer(created, 200);
      }
      if (String(url).endsWith("/run")) return answer(runState);
      return answer({ code: "not_found", message: "not found" }, 404);
    });
    vi.stubGlobal("fetch", fetchMock);

    render(<RunPage detail={taskDetail()} pull={142} />);
    const addBtn = await screen.findByRole("button", { name: "Add check" });
    expect(addBtn).toBeEnabled();

    await user.click(addBtn);
    const dialog = screen.getByRole("dialog", { name: "Add check" });
    expect(
      within(dialog).getByText("Saves this persistent check definition without re-running the closed task."),
    ).toBeInTheDocument();

    await user.type(within(dialog).getByLabelText("What should it prove?"), "Redirect rejects protocol-relative host");
    await user.click(within(dialog).getByLabelText("Check kind"));
    await user.click(screen.getByRole("option", { name: "Test" }));
    await user.type(within(dialog).getByLabelText("Command"), "pnpm test redirect-regression");
    await user.type(within(dialog).getByLabelText("What does it not prove? (optional)"), "External SSO providers");

    await user.click(within(dialog).getByRole("button", { name: "Save check" }));

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Add check" })).toBeNull());
    expect(await screen.findByText("Saved · not run")).toBeInTheDocument();
    expect(screen.getByText("pnpm test redirect-regression")).toBeInTheDocument();
    expect(screen.getByText("Redirect rejects protocol-relative host")).toBeInTheDocument();
    expect(screen.getByText("External SSO providers")).toBeInTheDocument();

    const posts = fetchMock.mock.calls.filter(([, init]) => init?.method === "POST");
    expect(posts).toHaveLength(1);
    expect(String(posts[0]![0])).toBe("/api/crew/tasks/task-redirect/checks");
    expect(JSON.parse(String(posts[0]![1]!.body))).toEqual({
      kind: "test",
      proves: "Redirect rejects protocol-relative host",
      does_not_prove: "External SSO providers",
      params: { run: "pnpm test redirect-regression" },
    });
    for (const [url] of fetchMock.mock.calls) {
      expect(String(url)).not.toMatch(/rerun-checks|prove-head/);
    }
  });

  it("supports kind-specific params such as http_probe and secret_scan", async () => {
    const user = userEvent.setup();
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/checks")) {
        const body = JSON.parse(String(init.body));
        return answer({
          id: "chk-probe-1",
          kind: body.kind,
          proves: body.proves,
          does_not_prove: null,
          label: `http_probe: ${body.params.url} (${body.params.expect_status})`,
          created_at: "2026-11-07T15:00:00Z",
        });
      }
      return answer(runPage());
    });
    vi.stubGlobal("fetch", fetchMock);

    render(<RunPage detail={taskDetail()} pull={142} />);
    await user.click(await screen.findByRole("button", { name: "Add check" }));
    const dialog = screen.getByRole("dialog", { name: "Add check" });

    await user.type(within(dialog).getByLabelText("What should it prove?"), "Health endpoint answers 200");
    await user.click(within(dialog).getByLabelText("Check kind"));
    await user.click(screen.getByRole("option", { name: "HTTP probe" }));
    const urlInput = within(dialog).getByLabelText("Loopback URL");
    await user.clear(urlInput);
    await user.type(urlInput, "http://127.0.0.1:4100/health");
    await user.click(within(dialog).getByRole("button", { name: "Save check" }));

    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Add check" })).toBeNull());
    const post = fetchMock.mock.calls.find(([, init]) => init?.method === "POST")!;
    expect(JSON.parse(String(post[1]!.body))).toEqual({
      kind: "http_probe",
      proves: "Health endpoint answers 200",
      does_not_prove: null,
      params: { url: "http://127.0.0.1:4100/health", expect_status: 200 },
    });
  });

  it("hides Add check on active tasks and saved-file snapshots, and disables it on remote", async () => {
    // Active task: hidden
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runningRunPage()))));
    const active = render(
      <RunPage detail={taskDetail({ row: { ...taskDetail().row, state: "verifying" } })} pull={null} />,
    );
    await screen.findByText("pass");
    expect(screen.queryByRole("button", { name: "Add check" })).toBeNull();
    active.unmount();

    // Opened from saved file: hidden
    const saved = render(
      <RunPage
        detail={taskDetail({ row: { ...taskDetail().row, id: "" } })}
        savedRun={runPage({ task: "" })}
        fromSavedFile
        pull={142}
      />,
    );
    expect(screen.getByText("Opened from a saved file · live task not on this device")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Add check" })).toBeNull();
    saved.unmount();

    // Remote window on finished live task: disabled with reason
    useConnection.setState({ remote: true });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage()))));
    render(<RunPage detail={taskDetail()} pull={142} />);
    const remoteBtn = await screen.findByRole("button", { name: "Add check" });
    expect(remoteBtn).toBeDisabled();
    expect(remoteBtn).toHaveAttribute("title", "Not available from another computer");
  });

  it("guards against double clicks while saving and surfaces server errors", async () => {
    const user = userEvent.setup();
    let resolvePost: (res: Response) => void = () => {};
    const fetchMock = vi.fn((url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/checks")) {
        return new Promise<Response>((resolve) => {
          resolvePost = resolve;
        });
      }
      return Promise.resolve(answer(runPage()));
    });
    vi.stubGlobal("fetch", fetchMock);

    render(<RunPage detail={taskDetail()} pull={142} />);
    await user.click(await screen.findByRole("button", { name: "Add check" }));
    const dialog = screen.getByRole("dialog", { name: "Add check" });
    await user.type(within(dialog).getByLabelText("What should it prove?"), "Guard holds");
    await user.type(within(dialog).getByLabelText("Command"), "npm test");

    const saveBtn = within(dialog).getByRole("button", { name: "Save check" });
    await user.click(saveBtn);
    await user.click(saveBtn);

    expect(fetchMock.mock.calls.filter(([, init]) => init?.method === "POST")).toHaveLength(1);
    expect(saveBtn).toBeDisabled();

    resolvePost(answer({ code: "invalid_input", message: "Check command refused by rule N1." }, 400));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Check command refused by rule N1.");
    expect(saveBtn).toBeEnabled();
  });
});

async function openDialog(fetchImpl?: (url: string, init?: RequestInit) => Promise<Response>) {
  const user = userEvent.setup();
  const fetchMock = vi.fn(fetchImpl ?? (async () => answer(runPage())));
  vi.stubGlobal("fetch", fetchMock);
  render(<RunPage detail={taskDetail()} pull={142} />);
  await user.click(await screen.findByRole("button", { name: "Add check" }));
  return { user, dialog: screen.getByRole("dialog", { name: "Add check" }), fetchMock };
}

function expectFooterAlert(dialog: HTMLElement, field: HTMLElement, text?: RegExp) {
  const alerts = within(dialog).getAllByRole("alert");
  expect(alerts).toHaveLength(1);
  const alert = alerts[0]!;
  expect(dialog.querySelector(".dialog-foot")).toContainElement(alert);
  if (text) expect(alert).toHaveTextContent(text);
  expect(field).toHaveFocus();
  expect(field).toHaveAttribute("aria-invalid", "true");
  expect(field.getAttribute("aria-describedby")?.split(/\s+/)).toContain(alert.id);
}

describe("Add check validation visibility and focus (UX-745)", () => {
  it("focuses blank proof, links aria-describedby to .dialog-foot alert, preserves draft, and re-focuses on repeat", async () => {
    const { user, dialog, fetchMock } = await openDialog();
    const proves = within(dialog).getByLabelText("What should it prove?");
    const cmd = within(dialog).getByLabelText("Command");
    const save = within(dialog).getByRole("button", { name: "Save check" });

    await user.type(cmd, "npm test");
    await user.click(save);
    expectFooterAlert(dialog, proves, /what this check should prove/i);
    expect(cmd).toHaveValue("npm test");
    expect(fetchMock.mock.calls.filter(([, init]) => init?.method === "POST")).toHaveLength(0);

    save.focus();
    await user.click(save);
    expectFooterAlert(dialog, proves, /what this check should prove/i);

    await user.type(proves, "Checks pass");
    expect(proves).not.toHaveAttribute("aria-invalid");
  });

  it("scrolls invalid field into .dialog-body using exact zoom-safe viewportBounds scale math", async () => {
    const prevZoom = document.documentElement.style.zoom;
    document.documentElement.style.zoom = "1.25";
    try {
      const { user, dialog } = await openDialog();
      const body = dialog.querySelector<HTMLElement>(".dialog-body")!;
      const proves = within(dialog).getByLabelText("What should it prove?");
      const field = proves.closest<HTMLElement>(".field")!;
      const save = within(dialog).getByRole("button", { name: "Save check" });
      let scrollTop = 0;
      Object.defineProperty(body, "clientHeight", { configurable: true, value: 160 });
      Object.defineProperty(body, "scrollHeight", { configurable: true, value: 600 });
      Object.defineProperty(body, "scrollTop", { configurable: true, get: () => scrollTop, set: (n: number) => { scrollTop = n; } });
      body.getBoundingClientRect = () => new DOMRect(0, 100, 400, 200);
      field.getBoundingClientRect = () => new DOMRect(0, 420, 360, 66);
      proves.getBoundingClientRect = () => new DOMRect(0, 450, 360, 36);

      await user.click(save);
      expect(proves).toHaveFocus();
      expect(scrollTop).toBeCloseTo(158.8, 1);

      // Clipped above via .field label even though input top (92) is inside viewTop (80) + clearance (10)
      scrollTop = 200;
      field.getBoundingClientRect = () => new DOMRect(0, 85, 360, 66);
      proves.getBoundingClientRect = () => new DOMRect(0, 115, 360, 36);
      await user.click(save);
      expect(scrollTop).toBeCloseTo(178, 1);

      // Already visible inside .dialog-body -> no-op
      field.getBoundingClientRect = () => new DOMRect(0, 150, 360, 60);
      proves.getBoundingClientRect = () => new DOMRect(0, 175, 360, 35);
      await user.click(save);
      expect(scrollTop).toBeCloseTo(178, 1);
    } finally {
      document.documentElement.style.zoom = prevZoom;
    }
  });

  it("merges file_scope hint aria-describedby with alert id, restores hint-only on edit, and enforces footer CSS contract", async () => {
    const css = readFileSync(join(process.cwd(), "src/features/crew/runpage/runpage.css"), "utf8");
    expect(css).toContain("width: min(560px, calc((100vw - 32px) / var(--ui-scale, 1)));");
    expect(css).toMatch(/\.rp-dialog \.dialog-foot\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(css).toMatch(/\.rp-dialog-error\s*\{[^}]*flex:\s*1 0 100%;[^}]*max-height:\s*calc\(25dvh \/ var\(--ui-scale, 1\)\);/s);

    const { user, dialog } = await openDialog();
    await user.type(within(dialog).getByLabelText("What should it prove?"), "Only touches tests");
    await user.click(within(dialog).getByLabelText("Check kind"));
    await user.click(screen.getByRole("option", { name: "File scope" }));

    const patterns = within(dialog).getByLabelText("Allowed path patterns");
    const hintId = patterns.getAttribute("aria-describedby")!;
    expect(hintId).toBeTruthy();

    await user.click(within(dialog).getByRole("button", { name: "Save check" }));
    expectFooterAlert(dialog, patterns, /path pattern/i);
    expect(patterns.getAttribute("aria-describedby")?.split(/\s+/)).toEqual([hintId, within(dialog).getByRole("alert").id]);

    await user.type(patterns, "tests/**");
    expect(patterns).not.toHaveAttribute("aria-invalid");
    expect(patterns).toHaveAttribute("aria-describedby", hintId);
  });

  it("focuses visual_compare and performance_budget fields in visual DOM order and clears on kind switch", async () => {
    const { user, dialog, fetchMock } = await openDialog();
    await user.type(within(dialog).getByLabelText("What should it prove?"), "Visual match");
    await user.click(within(dialog).getByLabelText("Check kind"));
    await user.click(screen.getByRole("option", { name: "Visual compare" }));

    const serve = within(dialog).getByLabelText("Serve command");
    const url = within(dialog).getByLabelText("Loopback URL");
    const frame = within(dialog).getByLabelText("Frame name");
    const baseline = within(dialog).getByLabelText("Baseline PNG path");
    const tolerance = within(dialog).getByLabelText("Tolerance (permille, optional)");
    const save = within(dialog).getByRole("button", { name: "Save check" });

    await user.click(save);
    expectFooterAlert(dialog, serve);
    await user.type(serve, "npm run preview");
    await user.click(save);
    expectFooterAlert(dialog, frame);
    await user.type(frame, "login-page");
    await user.click(save);
    expectFooterAlert(dialog, baseline);
    await user.type(baseline, "tests/login.png");
    fireEvent.change(tolerance, { target: { value: "-1" } });
    await user.click(save);
    expectFooterAlert(dialog, tolerance, /whole number/i);
    expect(serve).toHaveValue("npm run preview");
    expect(url).toHaveValue("http://127.0.0.1:3000/");
    expect(frame).toHaveValue("login-page");
    expect(baseline).toHaveValue("tests/login.png");

    await user.click(within(dialog).getByLabelText("Check kind"));
    await user.click(screen.getByRole("option", { name: "Performance budget" }));
    expect(within(dialog).queryAllByRole("alert")).toHaveLength(0);

    const perfServe = within(dialog).getByLabelText("Serve command");
    const maxInput = within(dialog).getByLabelText("Max value");
    await user.clear(perfServe);
    await user.click(save);
    expectFooterAlert(dialog, perfServe);
    await user.type(perfServe, "npm run preview");
    await user.clear(maxInput);
    await user.type(maxInput, "0");
    await user.click(save);
    expectFooterAlert(dialog, maxInput, /at least 1/i);
    expect(fetchMock.mock.calls.filter(([, init]) => init?.method === "POST")).toHaveLength(0);
  });

  it("restores focus to Save check after busy-blur on server rejection, preserves draft, and retries cleanly", async () => {
    let attempts = 0;
    let resolveFirst: (res: Response) => void = () => {};
    let runState = runPage();
    const { user, dialog, fetchMock } = await openDialog(async (url, init) => {
      if (init?.method === "POST" && String(url).endsWith("/checks")) {
        attempts += 1;
        if (attempts === 1) return new Promise<Response>((resolve) => { resolveFirst = resolve; });
        const body = JSON.parse(String(init.body));
        const created = { id: "chk-retry-1", kind: body.kind, proves: body.proves, does_not_prove: null, label: body.params.run, created_at: "2026-11-07T15:00:00Z" };
        runState = runPage({ added_checks: [created] });
        return answer(created, 200);
      }
      return answer(runState);
    });

    const proves = within(dialog).getByLabelText("What should it prove?");
    const cmd = within(dialog).getByLabelText("Command");
    const save = within(dialog).getByRole("button", { name: "Save check" });
    await user.type(proves, "Retry preserves draft");
    await user.type(cmd, "npm test");
    save.focus();
    await user.click(save);
    expect(save).toBeDisabled();
    document.body.tabIndex = -1; document.body.focus(); document.body.removeAttribute("tabindex");
    expect(document.activeElement).toBe(document.body);

    resolveFirst(answer({ code: "invalid_input", message: "Rule N1 rejected command." }, 400));
    const alert = await within(dialog).findByRole("alert");
    expect(alert).toHaveTextContent("Rule N1 rejected command.");
    expect(dialog.querySelector(".dialog-foot")).toContainElement(alert);
    expect(save).toBeEnabled();
    expect(save).toHaveFocus();
    expect(proves).not.toHaveAttribute("aria-invalid");
    expect(proves).toHaveValue("Retry preserves draft");
    expect(cmd).toHaveValue("npm test");

    await user.click(save);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Add check" })).toBeNull());
    expect(fetchMock.mock.calls.filter(([, init]) => init?.method === "POST")).toHaveLength(2);
    expect(await screen.findByText("Retry preserves draft")).toBeInTheDocument();
  });

  it("does not steal deliberate focus moved elsewhere while a check save is in flight", async () => {
    let resolvePost: (res: Response) => void = () => {};
    const { user, dialog } = await openDialog(async (url, init) => {
      if (init?.method === "POST" && String(url).endsWith("/checks")) {
        return new Promise<Response>((resolve) => { resolvePost = resolve; });
      }
      return answer(runPage());
    });

    await user.type(within(dialog).getByLabelText("What should it prove?"), "Keep user focus");
    await user.type(within(dialog).getByLabelText("Command"), "npm test");
    const save = within(dialog).getByRole("button", { name: "Save check" });
    const cmd = within(dialog).getByLabelText("Command");
    await user.click(save);
    expect(save).toBeDisabled();

    cmd.focus();
    expect(cmd).toHaveFocus();
    resolvePost(answer({ code: "invalid_input", message: "Rejected while editing." }, 400));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Rejected while editing.");
    expect(save).toBeEnabled();
    expect(cmd).toHaveFocus();
  });
});

describe("Add check pending save locks and unmount safety (UX-970)", () => {
  for (const outcome of ["refuse", "accept"] as const) {
    for (const edit of ["none", "purpose", "argument"] as const) {
      it(`locks controls while POST is pending (${outcome} / ${edit})`, async () => {
        let release!: () => void;
        const held = new Promise<void>((resolve) => { release = resolve; });
        const user = userEvent.setup();
        let runState = runPage();
        const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
          if (init?.method === "POST" && String(url) === "/api/crew/tasks/task-redirect/checks") {
            const body = JSON.parse(String(init.body));
            await held;
            if (outcome === "refuse") return answer({ code: "invalid_input", message: "Synthetic A refused" }, 400);
            const created = {
              id: "chk-saved-1",
              kind: body.kind,
              proves: body.proves,
              does_not_prove: body.does_not_prove ?? null,
              label: body.params.run,
              created_at: "2026-11-07T15:00:00Z",
            };
            runState = runPage({ added_checks: [created] });
            return answer(created, 200);
          }
          if (String(url).endsWith("/run")) return answer(runState);
          return answer({ code: "not_found", message: "not found" }, 404);
        });
        vi.stubGlobal("fetch", fetchMock);

        render(<RunPage detail={taskDetail()} pull={142} />);
        await user.click(await screen.findByRole("button", { name: "Add check" }));
        const dialog = screen.getByRole("dialog", { name: "Add check" });

        await user.type(within(dialog).getByLabelText("What should it prove?"), "Redirect rejects protocol-relative host");
        await user.click(within(dialog).getByLabelText("Check kind"));
        await user.click(screen.getByRole("option", { name: "Test" }));
        await user.type(within(dialog).getByLabelText("Command"), "pnpm test redirect-regression");
        await user.type(within(dialog).getByLabelText("What does it not prove? (optional)"), "External SSO providers");

        const save = within(dialog).getByRole("button", { name: "Save check" });
        await user.click(save);
        const posts = () => fetchMock.mock.calls.filter(([, init]) => init?.method === "POST");
        await waitFor(() => expect(posts()).toHaveLength(1));
        expect(JSON.parse(String(posts()[0]![1]!.body)).proves).toBe("Redirect rejects protocol-relative host");

        const field = within(dialog).getByLabelText(edit === "argument" ? "Command" : "What should it prove?") as HTMLInputElement;
        const limitField = within(dialog).getByLabelText("What does it not prove? (optional)") as HTMLInputElement;
        const kindBtn = within(dialog).getByLabelText("Check kind");
        expect(field.readOnly).toBe(true);
        expect(limitField.readOnly).toBe(true);
        expect(kindBtn).toHaveAttribute("aria-disabled", "true");
        expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeDisabled();

        if (edit !== "none") {
          await user.type(field, " draft B");
          expect(field.value).not.toContain("draft B");
          await user.click(kindBtn);
          expect(screen.queryByRole("listbox")).toBeNull();
        }

        await act(async () => { release(); await held; });

        if (outcome === "refuse") {
          const alert = await within(dialog).findByRole("alert");
          expect(alert).toHaveTextContent(/Synthetic A refused/);
          expect(dialog.querySelector(".dialog-foot")).toContainElement(alert);
          expect(within(dialog).getByLabelText("What should it prove?")).toHaveValue("Redirect rejects protocol-relative host");
          expect(within(dialog).getByLabelText("Command")).toHaveValue("pnpm test redirect-regression");
          expect(limitField).toHaveValue("External SSO providers");
          expect(field.readOnly).toBe(false);
          expect(kindBtn).not.toHaveAttribute("aria-disabled");
          expect(save).toBeEnabled();
          expect(edit === "none" ? save : kindBtn).toHaveFocus();
        } else {
          await waitFor(() => expect(screen.queryByRole("dialog", { name: "Add check" })).toBeNull());
          expect(await screen.findByText("Saved · not run")).toBeInTheDocument();
        }

        expect(posts()).toHaveLength(1);
        expect(String(posts()[0]![1]!.body)).not.toContain("draft B");
        for (const [url] of fetchMock.mock.calls) {
          expect(String(url)).not.toMatch(/rerun-checks|prove-head/);
        }
      });
    }
  }

  it("disables screenshot checkbox while saving and ignores resolution after unmount", async () => {
    let release!: (res: Response) => void;
    const held = new Promise<Response>((resolve) => { release = resolve; });
    const fetchMock = vi.fn((url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/checks")) return held;
      return Promise.resolve(answer(runPage()));
    });
    vi.stubGlobal("fetch", fetchMock);
    const user = userEvent.setup();
    const view = render(<RunPage detail={taskDetail()} pull={142} />);

    await user.click(await screen.findByRole("button", { name: "Add check" }));
    const dialog = screen.getByRole("dialog", { name: "Add check" });
    await user.type(within(dialog).getByLabelText("What should it prove?"), "Preview boots");
    await user.click(within(dialog).getByLabelText("Check kind"));
    await user.click(screen.getByRole("option", { name: "Preview" }));
    await user.type(within(dialog).getByLabelText("Serve command"), "npm run preview");
    const screenshot = within(dialog).getByLabelText("Capture screenshot") as HTMLInputElement;
    expect(screenshot).toBeEnabled();

    await user.click(within(dialog).getByRole("button", { name: "Save check" }));
    expect(screenshot).toBeDisabled();
    await user.click(screenshot);
    expect(screenshot.checked).toBe(false);

    view.unmount();
    await act(async () => {
      release(answer({ id: "chk-unmount", kind: "preview", proves: "Preview boots", does_not_prove: null, label: "npm run preview", created_at: "2026-11-07T15:00:00Z" }, 200));
    });
    expect(useUi.getState().toasts).toHaveLength(0);
  });
});
