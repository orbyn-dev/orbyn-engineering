import { useRef, useState } from "react";
import { useUi } from "../../../product/state/ui";
import { BotFace } from "./BotFace";
import { BotStatusPill } from "./BotStatusPill";
import { BotFaceStyleButton } from "./picker/BotFaceStyleButton";
import { FaceStylePicker } from "./picker/FaceStylePicker";
import { BOT_FACE_STYLES } from "./styles/meta";
import "./botFacesPreview.css";
import { ROLE_META, type BotFaceStyle, type BotRole, type BotSize, type BotState } from "./types";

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

/** Dev-only Orbyn Baby-Founder Bot Faces showcase (`#/preview/crew/bot-faces`). */
export default function BotFacesPreview() {
  const botAnimations = useUi((ui) => ui.botAnimations);
  const botFaceStyle = useUi((ui) => ui.botFaceStyle);
  const setPrefs = useUi((ui) => ui.setPrefs);
  const [activeStyle, setActiveStyle] = useState<BotFaceStyle>(botFaceStyle);
  const [replay, setReplay] = useState(0);
  const pair = useRef<HTMLDivElement>(null);
  const [handoff, setHandoff] = useState(0);

  const replayEvents = () => {
    setReplay((n) => n + 1);
    if (pair.current && !pair.current.querySelector("[data-offscreen]")) setHandoff((n) => n + 1);
  };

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
        <button
          type="button"
          className="bfp-toggle"
          aria-pressed={botAnimations}
          onClick={() => setPrefs({ botAnimations: !botAnimations })}
        >
          <span>Bot animations: {botAnimations ? "On" : "Off"}</span>
        </button>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>8 Baby-Founder Styles</b>
          <span>Interactive 4x2 picker + popover button · default style: Mochi</span>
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
              <BotFace
                role="chief_of_staff"
                faceStyle={styleMeta.id}
                state="idle"
                size={56}
                label={styleMeta.label}
              />
              <b>{styleMeta.label}</b>
              <small>{styleMeta.description}</small>
            </div>
          ))}
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>Crew Squad · Selected Style ({BOT_FACE_STYLES.find((s) => s.id === activeStyle)?.label ?? "Mochi"})</b>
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
                <BotStatusPill
                  className="bfp-float-pill"
                  state={item.state}
                  role={item.role}
                  label={item.pill}
                />
                <BotFace
                  role={item.role}
                  faceStyle={activeStyle}
                  state={item.state}
                  size={64}
                  label={ROLE_META[item.role].label}
                />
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
                <BotStatusPill
                  className="bfp-float-pill"
                  state={item.state}
                  role={item.role}
                  label={item.pill}
                />
                <BotFace
                  role={item.role}
                  faceStyle={activeStyle}
                  state={item.state}
                  size={40}
                  label={item.title}
                  reaction={replay && (item.state === "working" || item.state === "waiting")
                    ? { id: String(replay), kind: item.state === "waiting" ? "look-up" : "focus" } : undefined}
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
          <b>Confirmed events</b>
          <button type="button" className="bfp-toggle" disabled={!botAnimations} onClick={replayEvents}>
            Replay reactions
          </button>
        </div>
        <div className="bfp-hero-row">
          <div className="bfp-tile">
            <BotFace
              role="builder"
              faceStyle={activeStyle}
              size={48}
              reaction={replay ? { id: String(replay), kind: "success" } : undefined}
            />
            <b>Task succeeded</b>
            <span className="bfp-mspec">✓ lenses + celebratory smile</span>
          </div>
          <div className="bfp-tile">
            <div ref={pair} className="bfp-pair">
              <BotFace
                role="chief_of_staff"
                faceStyle={activeStyle}
                size={48}
                reaction={handoff ? { id: String(handoff), kind: "send" } : undefined}
              />
              <span aria-hidden="true">→</span>
              <BotFace
                role="reviewer"
                faceStyle={activeStyle}
                size={48}
                reaction={handoff ? { id: String(handoff), kind: "receive" } : undefined}
              />
            </div>
            <b>Handoff</b>
            <span className="bfp-mspec">Glance and acknowledge</span>
          </div>
        </div>
      </div>

      <div className="bfp-split-2">
        <div className="bfp-card">
          <div className="bfp-card-hd">
            <b>6-State Status Pill Strip</b>
            <span>Elevated &amp; compact sidebar pills</span>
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
          <span className="bfp-note">
            Under prefers-reduced-motion: reduce or when Bot animations is Off, all loops halt while pills and colors stay clear.
          </span>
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
                <BotFace
                  role={row.role}
                  faceStyle={activeStyle}
                  state={row.state}
                  size={row.size}
                  label={`${row.label} ${row.size}px`}
                />
              </div>
            ))}
          </div>
        </div>
      </div>

      <div className="bfp-card">
        <div className="bfp-card-hd">
          <b>Custom Bot Roles</b>
          <span>Custom glint/accent tint without rainbow-tinting the face</span>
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
