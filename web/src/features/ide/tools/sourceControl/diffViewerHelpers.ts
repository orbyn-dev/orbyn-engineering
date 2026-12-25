import type { RefObject } from "react";
import { highlight } from "../../../content";
import {
  useDiffSyntaxHighlights as useSharedDiffSyntaxHighlights,
  type Row,
} from "../../../../product/diff";

/** Applies Shiki syntax highlighting from features/content to mounted DiffPatch lines. */
export function useDiffSyntaxHighlights(
  hostRef: RefObject<HTMLDivElement | null>,
  path: string,
  binary: boolean,
  rows: readonly Row[],
  reapplyDeps: readonly unknown[],
) {
  useSharedDiffSyntaxHighlights(hostRef, path, binary, rows, reapplyDeps, highlight);
}
