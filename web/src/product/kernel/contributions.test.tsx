import { render, screen } from "@testing-library/react";
import type { JSX } from "react";
import { describe, expect, it } from "vitest";
import { KernelView, registerView, viewRegistered } from "./contributions";

function Probe({ label }: { label: string }): JSX.Element {
  return <span>registered:{label}</span>;
}

function Legacy({ label }: { label: string }): JSX.Element {
  return <span>legacy:{label}</span>;
}

describe("Kernel static view contributions", () => {
  it("resolves a compiled view by stable id and passes its props", () => {
    registerView("test.kernel.probe.v1", Probe);
    expect(viewRegistered("test.kernel.probe.v1")).toBe(true);
    render(<KernelView id="test.kernel.probe.v1" label="one" />);
    expect(screen.getByText("registered:one")).toBeInTheDocument();
  });

  it("rejects duplicate and malformed view ids at startup", () => {
    registerView("test.kernel.duplicate.v1", Probe);
    expect(() => registerView("test.kernel.duplicate.v1", Legacy)).toThrow(/already registered/);
    expect(() => registerView("Bad View", Probe)).toThrow(/Invalid Kernel view id/);
    expect(() => registerView("a".repeat(97), Probe)).toThrow(/Invalid Kernel view id/);
    expect(viewRegistered("test.kernel.never.v1")).toBe(false);
  });

  it("falls back to the legacy import for an unregistered view and renders nothing without one", () => {
    render(<KernelView id="test.kernel.missing.v1" fallback={Legacy} label="two" />);
    expect(screen.getByText("legacy:two")).toBeInTheDocument();
    const { container } = render(<KernelView id="test.kernel.missing.v1" />);
    expect(container).toBeEmptyDOMElement();
  });
});
