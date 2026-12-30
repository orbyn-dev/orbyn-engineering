import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setBlocksApi } from "../blocksContract";
import { CommandBlocks } from "../CommandBlocks";
import { BLOCKS_PROPS as props, installBlocksApi as install, makeBlock as block } from "./test-support";

afterEach(() => {
  cleanup();
  setBlocksApi(null);
  vi.restoreAllMocks();
});

describe("UX-638: Block menu trigger ARIA state and toggle", () => {
  it("uses aria-haspopup and aria-expanded without aria-pressed across Enter, Space, Escape, and pointer toggle", async () => {
    install([block({ command: "git status" })]);
    const user = userEvent.setup();
    render(<CommandBlocks {...props} />);

    const card = await screen.findByRole("group", { name: "Command git status" });
    const trigger = within(card).getByRole("button", { name: "More" });

    expect(trigger).toHaveAttribute("aria-haspopup", "menu");
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).not.toHaveAttribute("aria-pressed");

    trigger.focus();
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("menu", { name: "Block menu" })).toBeVisible();
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(trigger).not.toHaveAttribute("aria-pressed");

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Block menu" })).toBeNull());
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).not.toHaveAttribute("aria-pressed");
    expect(trigger).toHaveFocus();

    await user.keyboard(" ");
    expect(await screen.findByRole("menu", { name: "Block menu" })).toBeVisible();
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Block menu" })).toBeNull());
    expect(trigger).toHaveFocus();

    await user.click(trigger);
    expect(await screen.findByRole("menu", { name: "Block menu" })).toBeVisible();
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(trigger).not.toHaveAttribute("aria-pressed");

    await user.click(trigger);
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Block menu" })).toBeNull());
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).not.toHaveAttribute("aria-pressed");

    await user.click(trigger);
    expect(await screen.findByRole("menu", { name: "Block menu" })).toBeVisible();
    expect(trigger).toHaveAttribute("aria-expanded", "true");
  });
});
