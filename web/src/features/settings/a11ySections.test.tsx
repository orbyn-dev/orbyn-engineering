import { act, render } from "@testing-library/react";
import { beforeAll, describe, expect, it } from "vitest";
import { SETTINGS_SECTIONS } from "../../product/state/route";
import { installMockFetch } from "../../test-support";
import { auditA11y } from "../crew/shared/a11yAudit.test-support";
import { SettingsPage } from "./SettingsPage";

/** The structural accessibility audit over every Settings section, on the mock service: names, heading order, ids and references. */
beforeAll(async () => {
  installMockFetch();
  await import("../../app/App");
}, 60_000);

describe("every Settings section passes the structural audit", () => {
  it.each([...SETTINGS_SECTIONS])("%s", async (section) => {
    installMockFetch();
    window.location.hash = `#/settings/${section}`;
    const { container } = render(<SettingsPage section={section} onClose={() => undefined} />);
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 400)); });
    expect(auditA11y(container)).toEqual([]);
  });
});
