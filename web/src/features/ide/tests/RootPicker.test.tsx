import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../api/types";
import { setViewportWidth } from "../../../test-support";
import { RootPicker } from "../RootPicker";

vi.mock("../../repos", () => ({
  canPickFolder: () => true,
  pickFolder: vi.fn().mockResolvedValue("/picked/folder"),
}));

const sampleProject: Project = {
  id: "proj-1",
  name: "Orbyn",
  path: "/tmp/orbyn",
  trusted: true,
  is_git: true,
  created_at: "",
  managed: false,
  scratch: false,
};

afterEach(() => {
  cleanup();
});

describe("RootPicker & IDE visual polish regressions", () => {
  it("uses .code-root-actions in Switch folder dialog so global .code-actions (opacity: 0) cannot hide buttons", () => {
    const { container } = render(
      <RootPicker projects={[sampleProject]} select={() => undefined} onClose={() => undefined} />,
    );

    expect(container.querySelector(".code-actions")).toBeNull();
    const actions = container.querySelector(".code-root-actions");
    expect(actions).not.toBeNull();
    expect(screen.getByRole("button", { name: "Open folder" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Clone repository" })).toBeVisible();
  });

  it("lays out AddRoot label, input, and Browse folders inside clean flex containers", () => {
    const { container } = render(
      <RootPicker projects={[sampleProject]} select={() => undefined} onClose={() => undefined} />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Open folder" }));
    expect(container.querySelector("form.code-add-root")).not.toBeNull();
    expect(container.querySelector(".code-add-root-field")).not.toBeNull();
    expect(container.querySelector(".code-add-root-label")).not.toBeNull();
    const row = container.querySelector(".code-add-root-row");
    expect(row).not.toBeNull();
    const input = screen.getByLabelText("Folder path");
    const browse = screen.getByRole("button", { name: "Browse folders" });
    expect(row!.contains(input)).toBe(true);
    expect(row!.contains(browse)).toBe(true);
  });

  it("UX-533: restores focus to the exact empty Code launcher on Escape or Cancel across widths", async () => {
    const user = userEvent.setup();
    for (const width of [1400, 390]) {
      setViewportWidth(width);
      const view = render(<RootPicker projects={[]} select={() => undefined} />);

      const openBtn = screen.getByRole("button", { name: "Open a folder" });
      openBtn.focus();
      await user.keyboard("{Enter}");
      expect(screen.getByLabelText("Folder path")).toHaveFocus();
      fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
      await waitFor(() => expect(screen.getByRole("button", { name: "Open a folder" })).toHaveFocus());

      const cloneBtn = screen.getByRole("button", { name: "Clone repository" });
      cloneBtn.focus();
      await user.keyboard("{Enter}");
      expect(screen.getByLabelText("Repository URL")).toHaveFocus();
      fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
      await waitFor(() => expect(screen.getByRole("button", { name: "Clone repository" })).toHaveFocus());

      await user.keyboard("{Enter}");
      await user.click(screen.getByRole("button", { name: "Cancel" }));
      await waitFor(() => expect(screen.getByRole("button", { name: "Clone repository" })).toHaveFocus());
      view.unmount();
    }
  });

  it("keeps IDE stylesheets free of scrollbar-width overrides, .code-actions collision, and broken cursors", () => {
    const ideCss = readFileSync(join(process.cwd(), "src/features/ide/ideWorkspace.css"), "utf8");
    const quitCss = readFileSync(join(process.cwd(), "src/app/shell/quit/codeQuit.css"), "utf8");
    const mainTsx = readFileSync(join(process.cwd(), "src/main.tsx"), "utf8");
    const baseCss = readFileSync(join(process.cwd(), "src/styles/base.css"), "utf8");

    expect(ideCss).not.toContain("scrollbar-width:");
    expect(ideCss).not.toMatch(/\.code-actions\b/);
    expect(ideCss).toContain(".code-root-actions");
    expect(ideCss).toContain("font-variant-ligatures: none;");
    expect(ideCss).toContain('input.code-input:not([type="checkbox"], [type="radio"])');
    expect(ideCss).toContain('.code-banner[data-tone="error"]');
    expect(ideCss).toContain('.code-banner[data-tone="warn"]');
    expect(ideCss).toContain('.code-banner[data-tone="info"]');
    expect(ideCss).toMatch(/\.code-row\s*\{[^}]*cursor:\s*default;/s);
    expect(ideCss).toMatch(/\.code-patch,\s*\.code-comparison pre\s*\{[^}]*cursor:\s*text;/s);

    expect(quitCss).toContain("font-variant-ligatures: none;");
    expect(quitCss).toContain("var(--shadow-popover)");

    expect(mainTsx).toContain("./styles/base.css");
    expect(baseCss).toContain("jetbrains-mono-latin-400-italic.woff2");
    expect(baseCss).toContain("jetbrains-mono-latin-600-normal.woff2");
    expect(baseCss).not.toContain(".woff)");
  });

  it("keeps all syntax palette tokens distinct and WCAG AA (>= 4.5:1) in Light, Dark, and Dim", () => {
    const tokensCss = readFileSync(join(process.cwd(), "src/styles/tokens.css"), "utf8");
    const block = (selector: string) => {
      const start = tokensCss.indexOf(`\n${selector} {`);
      expect(start).toBeGreaterThanOrEqual(0);
      return tokensCss.slice(start, tokensCss.indexOf("\n}", start));
    };
    const blocks = {
      light: [block(":root")],
      dark: [block(':root[data-theme="dark"]'), block(":root")],
      dim: [block(':root[data-theme="dark"][data-preset="dim"]'), block(':root[data-theme="dark"]'), block(":root")],
    } as const;
    const readHex = (theme: keyof typeof blocks, name: string): string => {
      for (const b of blocks[theme]) {
        const value = new RegExp(`${name}:\\s*(#[0-9a-f]{6});`, "i").exec(b)?.[1];
        if (value) return value;
      }
      throw new Error(`Missing ${name} in ${theme}`);
    };
    const luminance = (hex: string) => {
      const [r, g, b] = [0, 2, 4].map(i => {
        const v = parseInt(hex.slice(1 + i, 3 + i), 16) / 255;
        return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
      }) as [number, number, number];
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const ratio = (a: string, b: string) => {
      const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
      return (hi + 0.05) / (lo + 0.05);
    };

    const roles = [
      "--code-comment",
      "--code-string",
      "--code-number",
      "--code-keyword",
      "--code-function",
      "--code-type",
      "--code-variable",
    ];
    for (const theme of ["light", "dark", "dim"] as const) {
      const bg = readHex(theme, "--color-background");
      const values = roles.map(role => readHex(theme, role));
      expect(new Set(values).size, `${theme} syntax tokens should all be distinct`).toBe(roles.length);
      for (let i = 0; i < roles.length; i += 1) {
        const contrast = ratio(values[i]!, bg);
        expect(contrast, `${theme} ${roles[i]} (${values[i]}) on ${bg}`).toBeGreaterThanOrEqual(4.5);
      }
    }
  });
});
