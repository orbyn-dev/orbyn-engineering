import { useState } from "react";
import { useUi } from "../../../../product/state/ui";
import { BotFace } from "../BotFace";
import { BotStatusPill } from "../BotStatusPill";
import { BotFaceStyleButton } from "../picker/BotFaceStyleButton";
import { FaceStylePicker } from "../picker/FaceStylePicker";
import { BOT_FACE_STYLES } from "../styles/meta";
import "./botFacesPreview.css";
import { BOT_REACTION_SPECS } from "../reactions";
import {
  ROLE_META,
  type BotAnimMode,
  type BotFaceStyle,
  type BotReaction,
  type BotReactionKind,
  type BotRole,
  type BotSize,
  type BotState,
} from "../types";

let previewSession = 0;

const HERO_ROLES: ReadonlyArray<{
  role: Exclude<BotRole, "custom">;
  state: BotState;
  pill: string;
  subtitle: string;
}> = [
  { role: "chief_of_staff", state: "thinking", pill: "Planning", subtitle: "Lead · Gold pin" },
  { role: "builder", state: "working", pill: "Building app", subtitle: "Writer · Cream cap" },
  { role: "designer", state: "working", pill: "Designing UI", subtitle: "Pinstripe · Tongue" },
  { role: "reviewer", state: "thinking", pill: "Reviewing diff", subtitle: "Blue glint · 'o'" },
  { role: "qa", state: "working", pill: "Testing flow", subtitle: "Reverse cap · Emerald" },
  { role: "researcher", state: "working", pill: "Reading code", subtitle: "Sippy-coffee cup" },
];

const MOTION_STATES: ReadonlyArray<{
  state: BotState;
  role: Exclude<BotRole, "custom">;
  title: string;
  pill: string;
  spec: string;
}> = [
  { state: "idle", role: "researcher", title: "Idle", pill: "Idle", spec: "Squish + sprout" },
  { state: "thinking", role: "chief_of_staff", title: "Thinking", pill: "Thinking", spec: "Head tilt + 'o'" },
  { state: "working", role: "builder", title: "Working", pill: "Working", spec: "Hop + glint sweep" },
  { state: "compacting", role: "reviewer", title: "Compacting", pill: "Compacting", spec: "Compress pulse" },
  { state: "waiting", role: "chief_of_staff", title: "Waiting on you", pill: "Waiting", spec: "Wave + surprised" },
  { state: "failed", role: "builder", title: "Failed", pill: "Failed", spec: "Crooked × shades" },
];

const SCALE_ROWS: ReadonlyArray<{ size: BotSize; label: string; role: Exclude<BotRole, "custom">; state: BotState }> = [
  { size: 64, label: "Hero roster", role: "chief_of_staff", state: "thinking" },
  { size: 56, label: "Team card", role: "builder", state: "working" },
  { size: 48, label: "Crew overview", role: "builder", state: "working" },
  { size: 40, label: "Motion tile", role: "designer", state: "working" },
  { size: 32, label: "Active session", role: "reviewer", state: "working" },
  { size: 28, label: "Thread header strip", role: "reviewer", state: "thinking" },
  { size: 24, label: "Transcript attribution", role: "qa", state: "idle" },
  { size: 16, label: "Sidebar session row", role: "researcher", state: "working" },
];

const IDENTITIES: ReadonlyArray<{ role: Exclude<BotRole, "custom">; duty: string }> = [
  { role: "chief_of_staff", duty: "Coordinates assignments" },
  { role: "builder", duty: "Implements changes" },
  { role: "designer", duty: "Checks interaction and layout" },
  { role: "reviewer", duty: "Reviews the diff" },
  { role: "qa", duty: "Verifies the change" },
  { role: "researcher", duty: "Finds supporting evidence" },
];

const REACTIONS: ReadonlyArray<{
  kind: BotReactionKind;
  label: string;
  state: BotState;
  role: Exclude<BotRole, "custom">;
  note: string;
}> = [
  { kind: "assigned", label: "Assigned a task", state: "working", role: "builder", note: "Eyes brighten, quick lift and eager nod; once per new assignment." },
  { kind: "reading", label: "Reading or searching", state: "working", role: "researcher", note: "Head leans 2° subtle / 4° expressive with a 2 px shift; eyes scan twice, then settle." },
  { kind: "building", label: "Building or testing", state: "working", role: "builder", note: "Two concentrating dips on a meaningful phase change." },
  { kind: "waiting", label: "Waiting for a person", state: "waiting", role: "reviewer", note: "One curious upward glance; approval and action stay visible." },
  { kind: "handoff", label: "Handoff", state: "idle", role: "builder", note: "A lane glances right, the vertical strip glances down; recipient perks up." },
  { kind: "verified", label: "Verified success", state: "idle", role: "qa", note: "One small hop with smiling eyes; only a verified result." },
  { kind: "failure", label: "Failure, quota or lost connection", state: "failed", role: "builder", note: "A quiet settle; the specific recovery action carries the message." },
];

type ReactionVariant = "subtle" | "expressive" | "strip" | "static";
const VARIANTS: readonly ReactionVariant[] = ["subtle", "expressive", "static"];
const HANDOFF_VARIANTS: readonly ReactionVariant[] = ["subtle", "strip", "expressive", "static"];
const VARIANT_LABEL: Record<ReactionVariant, string> = {
  subtle: "Subtle",
  strip: "Subtle · strip",
  expressive: "Expressive",
  static: "Off · static",
};

const LOAD_KINDS: readonly BotReactionKind[] = ["assigned", "reading", "building", "waiting", "verified", "failure"];
const LOAD_ROLES: readonly Exclude<BotRole, "custom">[] = ["chief_of_staff", "builder", "designer", "reviewer", "qa", "researcher"];
const LOAD_STATE: Record<BotReactionKind, BotState> = {
  assigned: "working",
  reading: "working",
  building: "working",
  waiting: "waiting",
  handoff: "idle",
  verified: "idle",
  failure: "failed",
};
const SMALL_ROLES: readonly Exclude<BotRole, "custom">[] = ["chief_of_staff", "builder", "reviewer", "qa"];

/** Dev-only Orbyn Baby-Founder Bot Faces showcase (`#/preview/crew/bot-faces`). */
export default function BotFacesPreview() {
  const botAnimations = useUi((ui) => ui.botAnimations);
  const botAnimMode = useUi((ui) => ui.botAnimMode);
  const botFaceStyle = useUi((ui) => ui.botFaceStyle);
  const setPrefs = useUi((ui) => ui.setPrefs);
  const [activeStyle, setActiveStyle] = useState<BotFaceStyle>(botFaceStyle);
  const [session] = useState(() => ++previewSession);
  const [replay, setReplay] = useState(0);
  const mode: BotAnimMode = !botAnimations ? "off" : botAnimMode === "expressive" ? "expressive" : "subtle";
  const setMode = (next: BotAnimMode) => setPrefs({ botAnimations: next !== "off", botAnimMode: next });
  const event = (kind: BotReactionKind, variant: string, extra?: Partial<BotReaction>): BotReaction | undefined =>
    replay > 0 ? { id: `preview:${session}:${replay}:${kind}:${variant}`, kind, attempt: `replay-${replay}`, ...extra } : undefined;
  const replayEvents = () => setReplay((n) => n + 1);

  const slotFace = (item: (typeof REACTIONS)[number], variant: ReactionVariant) => (
    <BotFace
      role={item.role}
      faceStyle={activeStyle}
      state={item.state}
      size={40}
      halo
      animMode={variant === "expressive" ? "expressive" : "subtle"}
      animated={variant === "static" ? false : undefined}
      reaction={event(item.kind, variant)}
    />
  );

  const handoffFace = (variant: ReactionVariant, side: "sender" | "recipient") => (
    <BotFace
      role={side === "sender" ? "builder" : "reviewer"}
      faceStyle={activeStyle}
      state={side === "sender" ? "working" : "idle"}
      size={28}
      halo
      phaseSeed={side}
      animMode={variant === "expressive" ? "expressive" : "subtle"}
      animated={variant === "static" ? false : undefined}
      reaction={event("handoff", `${variant}:${side}`, { side, direction: variant === "strip" ? "down" : "right" })}
    />
  );

  return (
    <section id="crew-bot-faces" className="bfp-stage">
      <div className="bfp-toolbar">
        <div>
          <h1>Crew · Orbyn Baby-Founder Bot Faces</h1>
          <p>
            Pure-code SVG + CSS Baby-Founder avatars across 8 styles with GPU-composited motion (transform &amp; opacity
            only; halted under prefers-reduced-motion: reduce).
          </p>
        </div>
        <div className="bfp-mode-group" role="radiogroup" aria-label="Bot face animations">
          {(["subtle", "expressive", "off"] as const).map((value) => (
            <label key={value} className="bfp-mode-option" data-checked={mode === value ? "true" : "false"}>
              <input
                type="radio"
                name="bfp-motion"
                value={value}
                checked={mode === value}
                onChange={() => setMode(value)}
              />
              <span>{value === "subtle" ? "Subtle" : value === "expressive" ? "Expressive" : "Off"}</span>
            </label>
          ))}
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>8 Baby-Founder Styles</b>
          <span>Interactive 4x2 picker + popover button · default style: {BOT_FACE_STYLES.find((style) => style.id === botFaceStyle)?.label ?? "Mochi"}</span>
        </div>
        <FaceStylePicker
          value={activeStyle}
          onChange={setActiveStyle}
          previewRole="chief_of_staff"
          animated={botAnimations}
        />
        <div className="bfp-hero-row">
          {BOT_FACE_STYLES.map((styleMeta) => (
            <div key={styleMeta.id} className="bfp-tile">
              <BotFace role="chief_of_staff" faceStyle={styleMeta.id} state="idle" size={56} label={styleMeta.label} />
              <b>{styleMeta.label}</b>
              <small>{styleMeta.description}</small>
            </div>
          ))}
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>Crew Squad · Selected Style ({BOT_FACE_STYLES.find((style) => style.id === activeStyle)?.label ?? "Mochi"})</b>
          <BotFaceStyleButton
            role="chief_of_staff"
            botName="Preview Squad"
            value={activeStyle}
            onChange={setActiveStyle}
            size={32}
            animated={botAnimations}
          />
        </div>
        <div className="bfp-hero-row">
          {HERO_ROLES.map((item) => (
            <div key={item.role} className="bfp-tile">
              <div className="bfp-tile-avatar">
                <BotStatusPill className="bfp-float-pill" state={item.state} role={item.role} label={item.pill} />
                <BotFace role={item.role} faceStyle={activeStyle} state={item.state} size={64} label={ROLE_META[item.role].label} />
              </div>
              <b>{ROLE_META[item.role].label}</b>
              <small>{item.subtitle}</small>
            </div>
          ))}
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>Live Bot Motion States</b>
          <span>40 px faces · GPU-only (transform · opacity) · respects prefers-reduced-motion: reduce</span>
        </div>
        <div className="bfp-motion-grid">
          {MOTION_STATES.map((item) => (
            <div key={item.state} className="bfp-tile">
              <div className="bfp-tile-avatar">
                <BotStatusPill className="bfp-float-pill" state={item.state} role={item.role} label={item.pill} />
                <BotFace
                  role={item.role}
                  faceStyle={activeStyle}
                  state={item.state}
                  size={40}
                  label={item.title}
                  reaction={replay > 0 && (item.state === "working" || item.state === "waiting")
                    ? event(item.state === "waiting" ? "waiting" : "building", `state:${item.state}`)
                    : undefined}
                />
              </div>
              <b>{item.title}</b>
              <span className="bfp-mspec">{item.spec}</span>
            </div>
          ))}
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>Playful bot reactions</b>
          <button type="button" className="bfp-toggle" disabled={!botAnimations} onClick={replayEvents}>Replay reactions</button>
        </div>
        <p className="bfp-note">
          Pass 618/619 reactions from motion.botReactions: each plays once per event + attempt, inside the fixed face
          slot, with zero layout shift. The Off / static card is the reduced-motion alternative; handoff follows the
          layout (right in a lane, down in the vertical strip).
        </p>
        <div className="bfp-react-grid">
          {REACTIONS.map((item) => (
            <div className="bfp-react" key={item.kind}>
              <div className="bfp-react-hd">
                <b>{item.label}</b>
                <span className="bfp-mspec">
                  {BOT_REACTION_SPECS[item.kind].durationMs} ms · {BOT_REACTION_SPECS[item.kind].easingName}
                </span>
              </div>
              <div className="bfp-react-row">
                {(item.kind === "handoff" ? HANDOFF_VARIANTS : VARIANTS).map((variant) => (
                  <div key={variant} className="bfp-react-variant" data-variant={variant}>
                    {item.kind === "handoff" ? (
                      variant === "strip" ? (
                        <div className="bfp-slot bfp-slot-strip">
                          {handoffFace(variant, "sender")}
                          <span aria-hidden="true">↓</span>
                          {handoffFace(variant, "recipient")}
                        </div>
                      ) : (
                        <div className="bfp-slot bfp-slot-pair">
                          {handoffFace(variant, "sender")}
                          <span aria-hidden="true">→</span>
                          {handoffFace(variant, "recipient")}
                        </div>
                      )
                    ) : (
                      <div className="bfp-slot">{slotFace(item, variant)}</div>
                    )}
                    <small>{VARIANT_LABEL[variant]}</small>
                  </div>
                ))}
              </div>
              <span className="bfp-react-note">{item.note}</span>
            </div>
          ))}
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>Each bot keeps its identity</b>
          <span>Shape, colour, eyes and personality unchanged; reactions move only the eyes, head and an optional smile</span>
        </div>
        <div className="bfp-identities">
          {IDENTITIES.map((item) => (
            <div key={item.role} className="bfp-identity">
              <BotFace role={item.role} faceStyle={activeStyle} state="idle" size={40} animated={false} label={ROLE_META[item.role].label} />
              <div>
                <b>{ROLE_META[item.role].label}</b>
                <small>{item.duty}</small>
              </div>
            </div>
          ))}
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>Twenty faces under synthetic load</b>
          <span>20 simultaneous faces · only transform and opacity · timers stop in hidden panes and offscreen rows</span>
        </div>
        <div className="bfp-load" role="img" aria-label="Twenty bot faces in fixed slots">
          {Array.from({ length: 20 }, (_, index) => {
            const kind = LOAD_KINDS[index % LOAD_KINDS.length]!;
            return (
              <span className="bfp-load-slot" key={index} data-bot-load-face={index}>
                <BotFace
                  role={LOAD_ROLES[index % LOAD_ROLES.length]!}
                  faceStyle={activeStyle}
                  state={LOAD_STATE[kind]}
                  size={28}
                  halo={false}
                  phaseSeed={`load-${index}`}
                  reaction={event(kind, `load:${index}`)}
                />
              </span>
            );
          })}
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>Small icons stay still</b>
          <span>16 and 24 px faces keep a durable expression and text; reactions only move faces at 28 px and above</span>
        </div>
        <div className="bfp-small-row">
          {[16, 24].map((size) => (
            <div key={size} className="bfp-small-group">
              <span className="bfp-mspec">{size} px</span>
              {SMALL_ROLES.map((role) => (
                <span key={role} className="bfp-mini">
                  <BotFace
                    role={role}
                    faceStyle={activeStyle}
                    state="working"
                    size={size as BotSize}
                    phaseSeed={`small-${size}-${role}`}
                    reaction={event("assigned", `small:${size}:${role}`)}
                  />
                  <span>{ROLE_META[role].label}</span>
                </span>
              ))}
            </div>
          ))}
        </div>
        <span className="bfp-note">
          Under prefers-reduced-motion: reduce, or when Bot face animations is Off, every reaction keeps its static
          alternative and no loop runs. Small icons and status pills stay still with their text and check marks.
        </span>
      </div>

      <div className="bfp-split-2">
        <div className="bfp-card">
          <div className="bfp-card-hd">
            <b>6-State Status Pill Strip</b>
            <span>Elevated &amp; compact Pass 598 sidebar pills</span>
          </div>
          <div className="bfp-pill-group">
            <span className="bfp-pill-group-label">Elevated</span>
            <div className="bfp-pill-strip">
              <BotStatusPill state="thinking" role="chief_of_staff" label="Planning" />
              <BotStatusPill state="working" role="builder" label="Building app" />
              <BotStatusPill state="thinking" role="reviewer" label="Reviewing diff" />
              <BotStatusPill state="waiting" label="Waiting on you" />
              <BotStatusPill state="compacting" label="Compacting" />
              <BotStatusPill state="idle" label="Idle" />
              <BotStatusPill state="failed" label="Failed" />
            </div>
          </div>
          <div className="bfp-pill-group">
            <span className="bfp-pill-group-label">Compact sidebar</span>
            <div className="bfp-pill-strip">
              <BotStatusPill compact state="working" role="builder" label="Running" />
              <BotStatusPill compact state="thinking" role="chief_of_staff" label="Planning" />
              <BotStatusPill compact state="waiting" label="Waiting" />
              <BotStatusPill compact state="compacting" label="Compacting" />
              <BotStatusPill compact muted state="idle" label="Idle" />
              <BotStatusPill compact state="failed" label="Failed" />
            </div>
          </div>
        </div>

        <div className="bfp-card">
          <div className="bfp-card-hd">
            <b>Scale Reference</b>
            <span>64 · 56 · 48 · 40 · 32 · 28 · 24 · 16 px</span>
          </div>
          <div className="bfp-scale-list">
            {SCALE_ROWS.map((row) => (
              <div key={row.size} className="bfp-scale-row">
                <div className="bfp-scale-meta">
                  <span className="bfp-scale-sz">{row.size}px</span>
                  <b>{row.label}</b>
                </div>
                <BotFace role={row.role} faceStyle={activeStyle} state={row.state} size={row.size} label={`${row.label} ${row.size}px`} />
              </div>
            ))}
          </div>
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>Custom Bot Roles</b>
          <span>Custom glint and accent tint without rainbow-tinting the face</span>
        </div>
        <div className="bfp-custom-row">
          <BotFace role="custom" faceStyle={activeStyle} size={40} state="idle" label="Default custom" />
          <BotFace role="custom" faceStyle={activeStyle} color="var(--tint-4)" size={40} state="thinking" label="Custom violet glint" />
          <BotFace role="custom" faceStyle={activeStyle} color="var(--tint-5)" size={40} state="working" label="Custom cyan glint" />
          <BotFace role="custom" faceStyle={activeStyle} color="var(--tint-3)" size={40} state="waiting" label="Custom emerald waiting" />
          <BotFace role="custom" faceStyle={activeStyle} color="var(--tint-0)" size={40} state="failed" label="Custom failed" />
        </div>
      </div>
    </section>
  );
}
