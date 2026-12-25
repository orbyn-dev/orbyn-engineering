import { screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import { canSendPersonKey, forgetPersonKey } from "../../api/personKey";
import { installMockFetch } from "../../test-support";
import {
  CODE_RUN_ID as RUN,
  codeRunCancelButton as cancelButton,
  codeRunFooter as footer,
  makeCodeRunRecord as record,
  showCodeRun as show,
} from "./tests/test-support";
import { resetCodeRuns } from "./useCodeRun";

// Deliberately no `vi.mock("../../api/personKey")`: RunBlockCancel.test.tsx replaces `canSendPersonKey`, so only this file runs
// the real browser-tab check from the block to the module.

let mock: MockApi;
beforeEach(() => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  resetCodeRuns();
  mock = installMockFetch();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.stubGlobal("__ORBYN_PREVIEWS__", true);
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  forgetPersonKey();
});

describe("the Cancel run button in a browser tab", () => {
  it("is not drawn where the page has no shell bridge and no dev preview, so it cannot send the person key", async () => {
    mock.codeMode.putRun(record());
    show(record());
    await screen.findByText("Calls · 0");
    expect(footer()).toHaveTextContent("Running");
    expect(screen.getByText(RUN)).toBeInTheDocument();
    expect(canSendPersonKey()).toBe(false);
    expect(cancelButton()).toBeNull();
    expect(document.querySelector(".cm-cancel")).toBeNull();
  });
});
