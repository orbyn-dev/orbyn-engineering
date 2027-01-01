import { useLayoutEffect, useRef, useState, type RefObject } from "react";
import { viewportBounds } from "../../../../ui/usePopover";

export type OverflowChipKey = "issues" | "repos" | "prs" | "git";
export type FoldedChips = Record<OverflowChipKey, boolean>;
export const NO_FOLDED: FoldedChips = { issues: false, repos: false, prs: false, git: false };

const MIN_TITLE_WIDTH = 88;
const FOLD_ORDER: readonly OverflowChipKey[] = ["issues", "repos", "prs", "git"];

export function computeFoldedChips(m: {
  availableWidth: number; fixedWidth: number; crumbsGap: number; topbarGap: number;
  chips: Record<OverflowChipKey, { present: boolean; width: number }>;
}): FoldedChips {
  if (!Number.isFinite(m.availableWidth) || m.availableWidth < 0) return NO_FOLDED;
  const cost = (k: OverflowChipKey, g: number) => (m.chips[k].present ? m.chips[k].width + g : 0);
  const costs = { issues: cost("issues", m.crumbsGap), repos: cost("repos", m.crumbsGap), prs: cost("prs", m.crumbsGap), git: cost("git", m.topbarGap) };
  let remaining = costs.issues + costs.repos + costs.prs + costs.git;
  const budget = Math.max(0, m.availableWidth - m.fixedWidth);
  const folded: FoldedChips = { ...NO_FOLDED };
  for (const key of FOLD_ORDER) {
    if (remaining <= budget) break;
    if (m.chips[key].present) { folded[key] = true; remaining -= costs[key]; }
  }
  return folded;
}
const sameFolded = (a: FoldedChips, b: FoldedChips) => a.issues === b.issues && a.repos === b.repos && a.prs === b.prs && a.git === b.git;
const measureWidth = (el: Element | null, scale: number) => !el ? 0 : el instanceof HTMLElement && el.offsetWidth > 0 ? el.offsetWidth : Math.max(0, el.getBoundingClientRect().width / scale);

/** Measures the thread top bar against available space (including floating titlebar clearance) and folds overflowing chips. */
export function useTopBarOverflow({
  headerRef, crumbsRef, pageSubRef, branchGroupRef, togglesRef, enabled, narrow, resetKey, extraKey,
}: {
  headerRef: RefObject<HTMLElement | null>; crumbsRef: RefObject<HTMLElement | null>;
  pageSubRef: RefObject<HTMLElement | null>; branchGroupRef: RefObject<HTMLElement | null>;
  togglesRef: RefObject<HTMLElement | null>; enabled: boolean; narrow: boolean; resetKey: string; extraKey: string;
}): FoldedChips {
  const [folded, setFolded] = useState<FoldedChips>(NO_FOLDED);
  const foldedRef = useRef(NO_FOLDED);
  foldedRef.current = folded;
  const widthsRef = useRef<Record<OverflowChipKey, number>>({ issues: 0, repos: 0, prs: 0, git: 0 });
  const presentRef = useRef<Record<OverflowChipKey, boolean>>({ issues: false, repos: false, prs: false, git: false });
  const lastResetRef = useRef(resetKey);
  if (lastResetRef.current !== resetKey) {
    lastResetRef.current = resetKey;
    widthsRef.current = { issues: 0, repos: 0, prs: 0, git: 0 };
    presentRef.current = { issues: false, repos: false, prs: false, git: false };
  }

  useLayoutEffect(() => {
    if (!enabled) { setFolded((p) => (sameFolded(p, NO_FOLDED) ? p : NO_FOLDED)); return; }
    const recompute = () => {
      const [header, crumbs, toggles] = [headerRef.current, crumbsRef.current, togglesRef.current];
      if (!header || !crumbs || !toggles) return;
      const { scale } = viewportBounds();
      const headerW = header.clientWidth > 0 ? header.clientWidth : header.getBoundingClientRect().width / scale;
      if (headerW <= 0) { setFolded((p) => (sameFolded(p, NO_FOLDED) ? p : NO_FOLDED)); return; }
      const hStyle = getComputedStyle(header);
      const cStyle = getComputedStyle(crumbs);
      const barEndRaw = Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--bar-end-w")) || 0;
      const padRCss = Number.parseFloat(hStyle.paddingRight) || 0;
      const floatEnd = !narrow && barEndRaw > 0 && !header.closest(".thread-layout")?.querySelector(':scope > .context[data-mode="docked"]:not([data-closing])') && !header.closest(".shell")?.querySelector(':scope > .titlebar[data-bar="row"]');
      const availableWidth = Math.max(0, headerW - (Number.parseFloat(hStyle.paddingLeft) || 0) - (padRCss > 0 ? padRCss : floatEnd ? barEndRaw + 26 : 0));

      const topbarGap = Number.parseFloat(hStyle.columnGap) || 10;
      const crumbsGap = Number.parseFloat(cStyle.columnGap) || 8;
      const h1 = crumbs.querySelector("h1");
      const titleReserve = Math.min(MIN_TITLE_WIDTH, h1 && h1.scrollWidth > 0 ? h1.scrollWidth : MIN_TITLE_WIDTH);
      const extraW = [[".topbar-project", crumbsGap], [".crumb-slash", crumbsGap], [".session-progress, .session-follow", 8]]
        .reduce((sum, [sel, g]) => { const w = measureWidth(crumbs.querySelector(sel as string), scale); return sum + (w > 0 ? w + (g as number) : 0); }, 0);
      const subW = measureWidth(pageSubRef.current, scale);
      const fixedWidth = titleReserve + extraW + (subW > 0 ? subW + crumbsGap : 0) + measureWidth(toggles, scale) + topbarGap + 2;

      const updateChip = (key: OverflowChipKey, el: Element | null, allow: boolean, hasContent = true) => {
        if (allow && (!foldedRef.current[key] || widthsRef.current[key] === 0)) {
          const w = hasContent ? measureWidth(el, scale) : 0;
          presentRef.current[key] = Boolean(el) && hasContent && w > 0;
          if (w > 0) widthsRef.current[key] = w;
        }
      };
      updateChip("repos", crumbs.querySelector(".repos-chip"), true);
      updateChip("issues", crumbs.querySelector(".iss-chip-btn"), true);
      updateChip("prs", crumbs.querySelector(".pr-chip"), !narrow);
      updateChip("git", branchGroupRef.current, !narrow, Boolean(branchGroupRef.current?.children.length));

      const next = computeFoldedChips({
        availableWidth, fixedWidth, crumbsGap, topbarGap,
        chips: {
          issues: { present: presentRef.current.issues, width: widthsRef.current.issues },
          repos: { present: presentRef.current.repos, width: widthsRef.current.repos },
          prs: { present: !narrow && presentRef.current.prs, width: widthsRef.current.prs },
          git: { present: !narrow && presentRef.current.git, width: widthsRef.current.git },
        },
      });
      setFolded((p) => (sameFolded(p, next) ? p : next));
    };

    recompute();
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(recompute);
    const domMo = typeof MutationObserver === "undefined" ? null : new MutationObserver(recompute);
    const rootMo = typeof MutationObserver === "undefined" ? null : new MutationObserver(recompute);
    for (const el of [headerRef.current, crumbsRef.current, togglesRef.current, branchGroupRef.current]) if (el) ro?.observe(el);
    for (const el of [crumbsRef.current, branchGroupRef.current]) if (el) domMo?.observe(el, { childList: true, subtree: true, characterData: true });
    rootMo?.observe(document.documentElement, { attributes: true, attributeFilter: ["style", "data-window-frame"] });
    window.addEventListener("resize", recompute);
    return () => { ro?.disconnect(); domMo?.disconnect(); rootMo?.disconnect(); window.removeEventListener("resize", recompute); };
  }, [enabled, narrow, resetKey, extraKey, headerRef, crumbsRef, pageSubRef, branchGroupRef, togglesRef]);

  return enabled ? folded : NO_FOLDED;
}
