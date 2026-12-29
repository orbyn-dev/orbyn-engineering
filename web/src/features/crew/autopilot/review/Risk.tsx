import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { viewportBounds } from "../../../../ui/usePopover";
import { Act, Box, EffectTag, RiskChip, reasonIcon, Tag } from "./Parts";
import { Banner } from "./Banner";
import { CrewFrame } from "./CrewFrame";
import { TIER_LABEL, type RiskReport } from "./model";
import { popoverRows } from "./sampleRisk";
import * as risk from "./sampleRisk";
import { board } from "./sampleMerge";

/** One task's tier and every reason behind it. */
export function RiskCard({ report, heading }: { report: RiskReport; heading?: string }) {
  return (
    <section className="crew-card" aria-label={`${heading ?? report.title}: ${TIER_LABEL[report.tier]} risk`}>
      <h6>
        <RiskChip tier={report.tier} />
        <span>{heading ?? report.title}</span>
      </h6>
      <ul className="crew-reasons">
        {report.reasons.map((reason) => (
          <li key={reason.label}>
            {reasonIcon(reason.icon)}
            <b>{reason.label}</b>
            <span className={reason.muted ? "crew-muted" : undefined}>{reason.value}</span>
            <EffectTag effect={reason.effect} />
          </li>
        ))}
      </ul>
      {report.outcome ? (
        <Box heading={report.outcome.heading}>
          <p>{report.outcome.text}</p>
        </Box>
      ) : null}
    </section>
  );
}

const POP_EDGE = 8, POP_GAP = 6, POP_WIDTH = 380;

/** Clamps the risk popover inside the visual viewport around its trigger without overflowing narrow screens. */
export function placeRiskPopover(
  trigger: Pick<DOMRect, "left" | "top" | "bottom">,
  viewport: { left?: number; top?: number; width: number; height: number },
  size?: { width: number; height: number },
): { left: number; top: number; maxWidth: number; maxHeight: number } {
  const originLeft = viewport.left ?? 0, originTop = viewport.top ?? 0;
  const maxWidth = Math.min(POP_WIDTH, Math.max(0, viewport.width - POP_EDGE * 2));
  const maxHeight = Math.max(0, viewport.height - POP_EDGE * 2);
  const popWidth = Math.min(size?.width || maxWidth, maxWidth);
  const popHeight = Math.min(size?.height || 200, maxHeight);
  const minLeft = originLeft + POP_EDGE, minTop = originTop + POP_EDGE;
  const maxLeft = Math.max(minLeft, originLeft + viewport.width - POP_EDGE - popWidth);
  const maxTop = Math.max(minTop, originTop + viewport.height - POP_EDGE - popHeight);
  const clamp = (v: number, lo: number, hi: number) => Math.min(Math.max(v, lo), hi);
  const below = trigger.bottom + POP_GAP;
  const above = trigger.top - POP_GAP - popHeight;
  const top = below + popHeight <= originTop + viewport.height - POP_EDGE ? below : above >= minTop ? above : clamp(below, minTop, maxTop);
  return { left: clamp(trigger.left, minLeft, maxLeft), top, maxWidth, maxHeight };
}

function riskViewport() {
  const bounds = viewportBounds(), vv = window.visualViewport;
  if (vv && Number.isFinite(vv.width) && vv.width > 0 && Number.isFinite(vv.height) && vv.height > 0) {
    return {
      viewport: {
        left: Math.max(0, vv.offsetLeft) / bounds.scale,
        top: Math.max(0, vv.offsetTop) / bounds.scale,
        width: Math.min(bounds.width, vv.width / bounds.scale),
        height: Math.min(bounds.height, vv.height / bounds.scale),
      },
      scale: bounds.scale,
    };
  }
  return { viewport: { left: 0, top: 0, width: bounds.width, height: bounds.height }, scale: bounds.scale };
}

/** The reasons for a tier, opened from its chip. Escape or the chip closes it. */
export function RiskPopover({ tier, initiallyOpen }: { tier: "low" | "medium" | "high"; initiallyOpen?: boolean }) {
  const [open, setOpen] = useState(Boolean(initiallyOpen));
  const [layout, setLayout] = useState<{ left: number; top: number; maxWidth: number; maxHeight: number } | null>(null);
  const id = useId();
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popRef = useRef<HTMLDivElement>(null);

  const reposition = useCallback(() => {
    const trigger = triggerRef.current;
    if (!trigger) return;
    const { viewport, scale } = riskViewport();
    const raw = trigger.getBoundingClientRect();
    const rect = scale === 1 ? raw : { left: raw.left / scale, top: raw.top / scale, bottom: raw.bottom / scale };
    const pop = popRef.current;
    const size = pop && pop.offsetWidth > 0 && pop.offsetHeight > 0 ? { width: pop.offsetWidth, height: pop.offsetHeight } : undefined;
    const next = placeRiskPopover(rect, viewport, size);
    setLayout((prev) => (prev && prev.left === next.left && prev.top === next.top && prev.maxWidth === next.maxWidth && prev.maxHeight === next.maxHeight ? prev : next));
  }, []);

  useLayoutEffect(() => {
    if (!open) return;
    reposition();
  }, [open, reposition, layout?.maxWidth, layout?.maxHeight]);

  useEffect(() => {
    if (!open) return;
    const vv = window.visualViewport, pop = popRef.current;
    const observer = typeof ResizeObserver === "undefined" || !pop ? null : new ResizeObserver(reposition);
    if (pop) observer?.observe(pop);
    const close = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setOpen(false);
      triggerRef.current?.focus();
    };
    document.addEventListener("keydown", close);
    window.addEventListener("resize", reposition);
    window.addEventListener("scroll", reposition, true);
    vv?.addEventListener("resize", reposition);
    vv?.addEventListener("scroll", reposition);
    return () => {
      observer?.disconnect();
      document.removeEventListener("keydown", close);
      window.removeEventListener("resize", reposition);
      window.removeEventListener("scroll", reposition, true);
      vv?.removeEventListener("resize", reposition);
      vv?.removeEventListener("scroll", reposition);
    };
  }, [open, reposition]);
  return (
    <span className="crew-popover-root">
      <button
        ref={triggerRef}
        type="button"
        className={`crew-risk crew-risk-${tier}`}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        onClick={() => setOpen((value) => !value)}
      >
        {TIER_LABEL[tier]}
      </button>
      {open ? (
        <div
          ref={popRef}
          className="crew-pop"
          id={id}
          role="dialog"
          aria-label={`Why ${TIER_LABEL[tier]}`}
          style={layout ?? undefined}
        >
          <h6>Why {TIER_LABEL[tier]}</h6>
          <dl className="crew-kv">
            {popoverRows.map((row) => (
              <div key={row.label}>
                <dt>{row.label}</dt>
                <dd>{row.value}</dd>
              </div>
            ))}
          </dl>
          <div className="crew-pop-acts">
            <Act label="How risk is scored" />
            <Act label="Open the diff" />
          </div>
        </div>
      ) : null}
    </span>
  );
}

function TaskCrumb({ title, tier, children }: { title: string; tier: "low" | "medium" | "high"; children?: ReactNode }) {
  return (
    <>
      <span className="crew-muted">All tasks</span>
      <b>{title}</b>
      {children ?? <RiskChip tier={tier} />}
    </>
  );
}

const TIER_RULE =
  "A score from the four reasons above, shown with its parts. Changes to login, sessions or permissions, keys, crypto, migrations, CI, dependency changes and large diffs count as High unless the changes are in a path class marked Low in .orbyn/crew.json. Any other file in an auth path only raises the score. A tier comes with its reasons.";

/** risk-reasons: Low, Medium and High side by side. */
export function RiskReasonsScreen() {
  return (
    <CrewFrame tab="Flow" reviewCount={7} crumbs={<><span className="crew-muted">All tasks</span><b>Risk tiers</b></>}>
      <div className="crew-grid3">
        <RiskCard report={risk.lowReport} />
        <RiskCard report={risk.mediumReport} />
        <RiskCard report={risk.highReport} />
      </div>
      <div className="crew-pad">
        <Box heading="How the tier is decided">
          <p>{TIER_RULE}</p>
        </Box>
      </div>
    </CrewFrame>
  );
}

export function RiskPopoverScreen() {
  return (
    <CrewFrame tab="Flow" reviewCount={7} crumbs={<TaskCrumb title="Use next in the auth redirect" tier="medium"><RiskPopover tier="medium" initiallyOpen /></TaskCrumb>}>
      <div className="crew-pad crew-popover-space" />
    </CrewFrame>
  );
}

export function RiskHighFullScreen() {
  return (
    <CrewFrame tab="Flow" reviewCount={7} crumbs={<TaskCrumb title="Rotate the signing key" tier="high" />}>
      <Banner tone="plain" heading="Merged by Crew at 15:02." text="High risk under Autopilot Full: it is at the top of your Review queue, with a 4-hour review window." actions={[{ label: "Open in Review", primary: true }]} />
      <div className="crew-pad">
        <div className="crew-narrow520">
          <RiskCard report={risk.highFullReport} heading="Why High" />
        </div>
      </div>
    </CrewFrame>
  );
}

export function RiskHighOnScreen() {
  return (
    <CrewFrame
      tab="Flow"
      reviewCount={7}
      crumbs={
        <TaskCrumb title="Rotate the signing key" tier="high">
          <RiskChip tier="high" />
          <span className="crew-end-acts">
            <Act label="Add reviewer" />
            <Act label="Round 1" />
          </span>
        </TaskCrumb>
      }
    >
      <Banner
        tone="amber"
        heading="Waiting for you before the merge."
        text="Autopilot is On for this repo, and this change is High risk."
        actions={[{ label: "Review", primary: true }, { label: "Send back to Build" }, { label: "Switch to Full" }]}
      />
      <div className="crew-pad">
        <div className="crew-narrow620">
          <RiskCard report={risk.highOnReport} heading="Why High" />
        </div>
      </div>
    </CrewFrame>
  );
}

export function RiskRaisedScreen() {
  return (
    <CrewFrame
      tab="Flow"
      reviewCount={7}
      crumbs={
        <TaskCrumb title="Use next in the auth redirect" tier="high">
          <RiskChip tier="high" />
          <Tag tone="hi">Raised from Medium</Tag>
        </TaskCrumb>
      }
    >
      <Banner
        tone="plain"
        heading="Raised to High risk."
        text="The Security review ran on Claude Code, the author’s engine, because no other vendor is signed in. That is weaker evidence, so Crew raised the tier."
        actions={[{ label: "Sign in to another engine", primary: true }]}
      />
      <div className="crew-pad">
        <div className="crew-narrow620">
          <RiskCard report={risk.raisedReport} heading="Why High" />
        </div>
      </div>
    </CrewFrame>
  );
}

export function RiskDemotedScreen() {
  return (
    <CrewFrame tab="Review" reviewCount={7} crumbs={<><span className="crew-muted">All tasks</span><b>Risk tiers</b></>}>
      <div className="crew-grid2">
        <RiskCard report={risk.demotedMedium} />
        <RiskCard report={risk.demotedLow} />
      </div>
      <div className="crew-pad">
        <Box heading="Where the area mode comes from (Planned)">
          <p>
            Autopilot by area measures each area of the code and moves it between your ceiling and On, and never above it. Open Autopilot by area for the record, the thresholds and Override… (its row in Settings › Crew is Planned).
          </p>
        </Box>
      </div>
    </CrewFrame>
  );
}

/** risk-board-card: each Taskboard card shows its tier and what happened to it. */
export function RiskBoardScreen() {
  return (
    <CrewFrame tab="Board" reviewCount={7}>
      <div className="crew-board">
        {board.map((column) => (
          <section key={column.label} className="crew-col" aria-label={column.label}>
            <div className={`crew-colh${column.tone === "warn" ? " crew-colh-warn" : ""}`}>
              <b>{column.label}</b>
              <span className="crew-count">{column.cards.length}</span>
            </div>
            {column.cards.map((card) => (
              <article key={card.title + column.label} className={`crew-tcard${card.needs ? " crew-tcard-needs" : ""}`}>
                <div className="crew-tk">
                  <b>implement</b>
                  <span>updated now</span>
                </div>
                <div className="crew-tt">{card.title}</div>
                <div className="crew-te">
                  <b>{card.engine}</b>
                  <span>{card.model}</span>
                </div>
                <div className="crew-tck">{card.checks}</div>
                <div className="crew-tln">{card.paths}</div>
                {card.needs ? <div className="crew-tln crew-tln-amber">{card.line}</div> : null}
                <div className="crew-tln">
                  <RiskChip tier={card.tier} />
                  {card.needs ? null : <span>{card.line}</span>}
                </div>
              </article>
            ))}
          </section>
        ))}
      </div>
    </CrewFrame>
  );
}
