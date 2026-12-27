import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { ProvidersSection } from "../../Providers";
import { authText } from "../providerWorkspaceData";
import { installProvidersMockLifecycle, makeEngine, openProvider } from "./test-support";

installProvidersMockLifecycle();

describe("UX-162 limited custom adapter sign-in status", () => {
  it("reports no sign-in action and points to header controls while unresolved adapters keep Sign-in unknown", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Custom adapter");
    expect(await screen.findByText("This adapter has no sign-in action")).toBeVisible();
    expect(screen.getByText(/Use Locate executable and Recheck in the header above, or open Advanced for runtime details\./)).toBeVisible();
    expect(screen.queryByText(/use Advanced for Locate executable and Recheck/i)).toBeNull();
    expect(screen.queryByText("Sign-in unknown")).toBeNull();
    expect(screen.getAllByText("No sign-in action").length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: "Locate executable" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Recheck" })).toBeVisible();

    const custom = makeEngine({ id: "acme-agent", name: "Custom adapter", auth: "unknown", tier: "acp" });
    const unresolved = makeEngine({ id: "codex", name: "Codex", auth: "unknown" });
    const notApplicable = makeEngine({ id: "codex", name: "Codex", auth: "not_applicable" });
    const signedIn = makeEngine({ id: "codex", name: "Codex", auth: "logged_in", account: "dev@example.com" });
    expect(authText(custom, null)).toBe("No sign-in action");
    expect(authText(unresolved, null)).toBe("Sign-in unknown");
    expect(authText(notApplicable, null)).toBe("Sign-in not required");
    expect(authText(signedIn, null)).toBe("Signed in · dev@example.com");
  });
});
