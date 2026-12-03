import { mkdirSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";

/** Writes a full-page screenshot named by the Designer's frame id to `$ORBYN_FRAME_EVIDENCE_DIR` (default `test-results/frame-evidence`). */
export async function frameEvidence(page: Page, id: string): Promise<void> {
  const dir = process.env.ORBYN_FRAME_EVIDENCE_DIR ?? "test-results/frame-evidence";
  mkdirSync(dir, { recursive: true });
  await page.screenshot({ path: join(dir, `${id}.png`), fullPage: true });
}
