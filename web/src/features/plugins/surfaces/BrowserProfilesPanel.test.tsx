import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as pluginsEndpoints from "../../../api/endpoints/plugins";
import * as pluginsApi from "../api";
import { BrowserProfilesPanel } from "./BrowserProfilesPanel";

describe("BrowserProfilesPanel accessibility", () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it("drops trailing ellipsis from row action aria-labels while preserving visible labels", async () => {
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([{ id: "p-1", name: "Work", in_use: false }]);
    render(<BrowserProfilesPanel />);
    expect(await screen.findByRole("button", { name: "Rename Work" })).toHaveTextContent("Rename…");
    expect(screen.getByRole("button", { name: "Clear Work" })).toHaveTextContent("Clear…");
    expect(screen.getByRole("button", { name: "Delete Work" })).toHaveTextContent("Delete…");
  });

  it("restores focus to New profile on cancel/create without stealing external focus", async () => {
    let profiles: Array<{ id: string; name: string; in_use: boolean }> = [];
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockImplementation(async () => [...profiles]);
    const queue: Array<(p: { id: string; name: string; in_use: boolean }) => void> = [];
    vi.spyOn(pluginsApi, "createBrowserProfile").mockImplementation(() => new Promise((resolve) => {
      queue.push((created) => { profiles = [...profiles, created]; resolve(created); });
    }));

    const user = userEvent.setup();
    render(<><button type="button">Outside</button><BrowserProfilesPanel /></>);
    await user.click(await screen.findByRole("button", { name: "New profile" }));
    await user.keyboard("{Escape}");
    expect(await screen.findByRole("button", { name: "New profile" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "New profile" }));
    await user.type(screen.getByRole("textbox", { name: "Profile name" }), "Work");
    await user.click(screen.getByRole("button", { name: "Create" }));
    queue.shift()?.({ id: "p-1", name: "Work", in_use: false });
    expect(await screen.findByText("Work")).toBeVisible();
    await waitFor(() => expect(screen.getByRole("button", { name: "New profile" })).toHaveFocus());

    await user.click(screen.getByRole("button", { name: "New profile" }));
    await user.type(screen.getByRole("textbox", { name: "Profile name" }), "Personal");
    await user.click(screen.getByRole("button", { name: "Create" }));
    const outside = screen.getByRole("button", { name: "Outside" });
    outside.focus();
    queue.shift()?.({ id: "p-2", name: "Personal", in_use: false });
    await waitFor(() => expect(screen.getByRole("button", { name: "New profile" })).toBeVisible());
    expect(outside).toHaveFocus();
  });
});

const UNPAIRED_SURROGATE =
  /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/;

function assertValidUnicode(text: string) {
  expect(text).not.toMatch(UNPAIRED_SURROGATE);
}

async function inspectNineFields(
  user: ReturnType<typeof userEvent.setup>,
  row: HTMLElement,
  expectedLabel: string,
  expectedTitle?: string,
) {
  const visibleEl = row.querySelector(".bp-name b");
  expect(visibleEl).not.toBeNull();
  const visibleName = visibleEl?.textContent ?? "";
  expect(visibleName).toBe(expectedLabel);
  if (expectedTitle !== undefined) {
    expect(visibleEl).toHaveAttribute("title", expectedTitle);
  }
  assertValidUnicode(visibleEl?.getAttribute("title") ?? "");

  const accLabel = expectedLabel.trim().replace(/\s+/g, " ");
  const expectedRowName = `${accLabel}Not openRename… Clear… Delete…`;
  expect(row).toHaveAccessibleName(expectedRowName);

  const renameBtn = within(row).getByRole("button", { name: `Rename ${accLabel}` });
  const clearBtn = within(row).getByRole("button", { name: `Clear ${accLabel}` });
  const deleteBtn = within(row).getByRole("button", { name: `Delete ${accLabel}` });

  await user.click(clearBtn);
  const clearDialog = await screen.findByRole("dialog");
  const clearAccTitle = `Clear the profile ${accLabel}?`;
  const clearHeading = within(clearDialog).getByRole("heading", { name: clearAccTitle });
  expect(clearDialog).toHaveAccessibleName(clearAccTitle);
  await user.click(within(clearDialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

  await user.click(deleteBtn);
  const deleteDialog = await screen.findByRole("dialog");
  const deleteAccTitle = `Delete the profile ${accLabel}?`;
  const deleteHeading = within(deleteDialog).getByRole("heading", { name: deleteAccTitle });
  expect(deleteDialog).toHaveAccessibleName(deleteAccTitle);
  await user.click(within(deleteDialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

  const fields = {
    visibleName,
    rowName: expectedRowName,
    renameName: renameBtn.getAttribute("aria-label") ?? "",
    clearName: clearBtn.getAttribute("aria-label") ?? "",
    deleteName: deleteBtn.getAttribute("aria-label") ?? "",
    clearDialogHeading: clearHeading.textContent ?? "",
    clearDialogName: clearAccTitle,
    deleteDialogHeading: deleteHeading.textContent ?? "",
    deleteDialogName: deleteAccTitle,
  };
  for (const value of Object.values(fields)) {
    assertValidUnicode(value);
  }
  return fields;
}

function expectAllFieldsDistinct(
  first: Awaited<ReturnType<typeof inspectNineFields>>,
  second: Awaited<ReturnType<typeof inspectNineFields>>,
) {
  (Object.keys(first) as Array<keyof typeof first>).forEach((key) => {
    expect(first[key]).not.toBe(second[key]);
  });
}

describe("BrowserProfilesPanel label disambiguation and Unicode shortening", () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it("disambiguates duplicate profile names across all nine fields and keeps cancel non-mutating", async () => {
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "p-1", name: "Work", in_use: false },
      { id: "p-2", name: "Work", in_use: false },
    ]);
    const clearSpy = vi.spyOn(pluginsApi, "clearBrowserProfile").mockResolvedValue(undefined);
    const deleteSpy = vi.spyOn(pluginsApi, "deleteBrowserProfile").mockResolvedValue(undefined);
    const renameSpy = vi.spyOn(pluginsApi, "renameBrowserProfile").mockResolvedValue({
      id: "p-1",
      name: "Work",
      in_use: false,
    });

    const user = userEvent.setup();
    render(<BrowserProfilesPanel />);
    const rows = (await screen.findAllByRole("row")).slice(1);
    expect(rows).toHaveLength(2);
    const [row1, row2] = rows;
    if (!row1 || !row2) throw new Error("Expected two profile rows");

    const fields1 = await inspectNineFields(user, row1, "Work (p-1)", "Work (p-1)");
    const fields2 = await inspectNineFields(user, row2, "Work (p-2)", "Work (p-2)");
    expectAllFieldsDistinct(fields1, fields2);

    await user.click(within(row1).getByRole("button", { name: "Rename Work (p-1)" }));
    const renameDialog = await screen.findByRole("dialog");
    expect(renameDialog).toHaveAccessibleName("Rename the profile Work (p-1)?");
    expect(within(renameDialog).getByRole("textbox", { name: "Profile name" })).toHaveValue("Work");
    await user.click(within(renameDialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    expect(clearSpy).not.toHaveBeenCalled();
    expect(deleteSpy).not.toHaveBeenCalled();
    expect(renameSpy).not.toHaveBeenCalled();
  });

  it("disambiguates long prefix-sharing IDs by shortest unique suffix", async () => {
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "01jqs123450000000000000001", name: "Work", in_use: false },
      { id: "01jqs123450000000000000002", name: "Work", in_use: false },
    ]);

    const user = userEvent.setup();
    render(<BrowserProfilesPanel />);
    const rows = (await screen.findAllByRole("row")).slice(1);
    const [row1, row2] = rows;
    if (!row1 || !row2) throw new Error("Expected two profile rows");

    const fields1 = await inspectNineFields(user, row1, "Work (…000001)");
    const fields2 = await inspectNineFields(user, row2, "Work (…000002)");
    expectAllFieldsDistinct(fields1, fields2);
  });

  it("keeps 41-emoji profiles intact and disambiguates over-limit Unicode prefixes without splitting surrogates", async () => {
    const apple41 = `${"🌐".repeat(40)}🍏`;
    const orange41 = `${"🌐".repeat(40)}🍊`;
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "p-1", name: apple41, in_use: false },
      { id: "p-2", name: orange41, in_use: false },
    ]);

    const user = userEvent.setup();
    const first = render(<BrowserProfilesPanel />);
    const rows41 = (await screen.findAllByRole("row")).slice(1);
    const [r41a, r41b] = rows41;
    if (!r41a || !r41b) throw new Error("Expected two 41-emoji rows");

    const fields41a = await inspectNineFields(user, r41a, apple41, apple41);
    const fields41b = await inspectNineFields(user, r41b, orange41, orange41);
    expectAllFieldsDistinct(fields41a, fields41b);
    first.unmount();

    const apple81 = `${"🌐".repeat(80)}🍏`;
    const orange81 = `${"🌐".repeat(80)}🍊`;
    const prefix79 = `${"🌐".repeat(79)}…`;
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "p-1", name: apple81, in_use: false },
      { id: "p-2", name: orange81, in_use: false },
    ]);

    render(<BrowserProfilesPanel />);
    const rows81 = (await screen.findAllByRole("row")).slice(1);
    const [r81a, r81b] = rows81;
    if (!r81a || !r81b) throw new Error("Expected two 81-emoji rows");

    const fields81a = await inspectNineFields(user, r81a, `${prefix79} (p-1)`, `${apple81} (p-1)`);
    const fields81b = await inspectNineFields(user, r81b, `${prefix79} (p-2)`, `${orange81} (p-2)`);
    expectAllFieldsDistinct(fields81a, fields81b);
  });

  it("keeps distinct ordinary profile names free of ID suffixes", async () => {
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "p-1", name: "Work", in_use: false },
      { id: "p-2", name: "Personal", in_use: false },
    ]);

    const user = userEvent.setup();
    render(<BrowserProfilesPanel />);
    const rows = (await screen.findAllByRole("row")).slice(1);
    const [row1, row2] = rows;
    if (!row1 || !row2) throw new Error("Expected two control rows");

    const fields1 = await inspectNineFields(user, row1, "Work", "Work");
    const fields2 = await inspectNineFields(user, row2, "Personal", "Personal");
    expectAllFieldsDistinct(fields1, fields2);
  });

  it("resolves 4-profile chained collisions and prefix-matching suffix-sharing IDs", async () => {
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "p-1", name: "Work", in_use: false },
      { id: "p-2", name: "Work", in_use: false },
      { id: "p-3", name: "Work (p-1)", in_use: false },
      { id: "p-4", name: "Work (p-1) (p-3)", in_use: false },
    ]);

    const user = userEvent.setup();
    const first = render(<BrowserProfilesPanel />);
    const rows = (await screen.findAllByRole("row")).slice(1);
    const [r1, r2, r3, r4] = rows;
    if (!r1 || !r2 || !r3 || !r4) throw new Error("Expected four chained rows");

    const collected = [
      await inspectNineFields(user, r1, "Work (p-1)"),
      await inspectNineFields(user, r2, "Work (p-2)"),
      await inspectNineFields(user, r3, "Work (p-1) (p-3)"),
      await inspectNineFields(user, r4, "Work (p-1) (p-3) (p-4)"),
    ];
    for (let i = 0; i < collected.length; i++) {
      for (let j = i + 1; j < collected.length; j++) {
        expectAllFieldsDistinct(collected[i]!, collected[j]!);
      }
    }
    first.unmount();

    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "alpha-profile-shared-suffix", name: "Work", in_use: false },
      { id: "beta-profile-shared-suffix", name: "Work", in_use: false },
    ]);
    render(<BrowserProfilesPanel />);
    await screen.findByText("Work (alpha-…)");
    const prefRows = screen.getAllByRole("row").slice(1);
    const [pr1, pr2] = prefRows;
    if (!pr1 || !pr2) throw new Error("Expected two suffix-sharing rows");
    expectAllFieldsDistinct(
      await inspectNineFields(user, pr1, "Work (alpha-…)"),
      await inspectNineFields(user, pr2, "Work (beta-p…)"),
    );
  });

  it("truncates ZWJ emoji and flag graphemes intact and disambiguates whitespace collisions", async () => {
    const zwj1 = `${"👨‍👩‍👧‍👦".repeat(80)}🇺🇸`;
    const zwj2 = `${"👨‍👩‍👧‍👦".repeat(80)}🇨🇦`;
    const zwjPrefix = `${"👨‍👩‍👧‍👦".repeat(79)}…`;
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "p-1", name: zwj1, in_use: false },
      { id: "p-2", name: zwj2, in_use: false },
    ]);

    const user = userEvent.setup();
    const first = render(<BrowserProfilesPanel />);
    const [zr1, zr2] = (await screen.findAllByRole("row")).slice(1);
    if (!zr1 || !zr2) throw new Error("Expected two ZWJ rows");
    const zf1 = await inspectNineFields(user, zr1, `${zwjPrefix} (p-1)`, `${zwj1} (p-1)`);
    const zf2 = await inspectNineFields(user, zr2, `${zwjPrefix} (p-2)`, `${zwj2} (p-2)`);
    expect(zf1.visibleName).not.toContain("\u200D…");
    expectAllFieldsDistinct(zf1, zf2);
    first.unmount();

    const flag1 = `${"🇺🇸".repeat(80)}🇨🇦`;
    const flag2 = `${"🇺🇸".repeat(80)}🇯🇵`;
    const flagPrefix = `${"🇺🇸".repeat(79)}…`;
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "p-1", name: flag1, in_use: false },
      { id: "p-2", name: flag2, in_use: false },
    ]);
    const second = render(<BrowserProfilesPanel />);
    await screen.findByText(`${flagPrefix} (p-1)`);
    const [fr1, fr2] = screen.getAllByRole("row").slice(1);
    if (!fr1 || !fr2) throw new Error("Expected two flag rows");
    expectAllFieldsDistinct(
      await inspectNineFields(user, fr1, `${flagPrefix} (p-1)`),
      await inspectNineFields(user, fr2, `${flagPrefix} (p-2)`),
    );
    second.unmount();

    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([
      { id: "p-1", name: "Work  1", in_use: false },
      { id: "p-2", name: "Work 1", in_use: false },
      { id: "p-3", name: "   ", in_use: false },
      { id: "p-4", name: "", in_use: false },
    ]);
    render(<BrowserProfilesPanel />);
    await screen.findByText("Work 1 (p-2)");
    const [wr1, wr2, wr3, wr4] = screen.getAllByRole("row").slice(1);
    if (!wr1 || !wr2 || !wr3 || !wr4) throw new Error("Expected four whitespace rows");
    expectAllFieldsDistinct(
      await inspectNineFields(user, wr1, "Work  1 (p-1)", "Work  1 (p-1)"),
      await inspectNineFields(user, wr2, "Work 1 (p-2)", "Work 1 (p-2)"),
    );
    expectAllFieldsDistinct(
      await inspectNineFields(user, wr3, "p-3", "p-3"),
      await inspectNineFields(user, wr4, "p-4", "p-4"),
    );
  });
});
