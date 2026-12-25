import { ToggleSwitch } from "../../../ui/native";
import { modeLabel, NotVerified, onOff, ValueText, type PaneProps } from "./ToolsShared";
import { textStepDefault, textStepLabel, textStepName, TEXT_STEP_COUNT } from "./textSteps";

function BooleanToolRow({
  label,
  value,
  canWrite,
  busy,
  onChange,
}: {
  label: string;
  value: boolean | null;
  canWrite: boolean;
  busy: boolean;
  onChange: (on: boolean) => void;
}) {
  return (
    <div className="dt-row">
      {canWrite ? (
        <ToggleSwitch
          className="dt-toggle"
          label={label}
          description={onOff(value) ?? "Unknown"}
          checked={value ?? false}
          disabled={busy}
          onChange={onChange}
        />
      ) : (
        <div className="dt-row-label">
          <b>{label}</b>
          <ValueText value={onOff(value)} />
        </div>
      )}
    </div>
  );
}

export function AppearancePane({ state, busy, canWrite, onChange }: PaneProps) {
  const appearance = state.appearance;
  return (
    <>
      <NotVerified />
      {state.controls.includes("appearance") ? (
        <div className="dt-row">
          <div className="dt-row-label">
            <b>Appearance</b>
            <ValueText value={modeLabel(appearance.mode)} />
          </div>
          {canWrite ? (
            <div className="dt-seg" role="group" aria-label="Appearance">
              {(["light", "dark"] as const).map((mode) => (
                <button
                  key={mode}
                  type="button"
                  aria-pressed={appearance.mode === mode}
                  disabled={busy}
                  onClick={() => onChange({ type: "appearance", mode })}
                >
                  {mode === "light" ? "Light" : "Dark"}
                </button>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
      {state.controls.includes("increase_contrast") ? (
        <BooleanToolRow
          label="Increase contrast"
          value={appearance.increase_contrast}
          canWrite={canWrite}
          busy={busy}
          onChange={(on) => onChange({ type: "increase_contrast", on })}
        />
      ) : null}
      {state.controls.includes("reduce_motion") ? (
        <BooleanToolRow
          label="Reduce motion"
          value={appearance.reduce_motion}
          canWrite={canWrite}
          busy={busy}
          onChange={(on) => onChange({ type: "reduce_motion", on })}
        />
      ) : null}
    </>
  );
}

export function TextPane({ state, platform, busy, canWrite, onChange }: PaneProps) {
  const text = state.text;
  const step = textStepName(text.step) === null ? null : text.step;
  // An unreadable step still leaves the buttons usable: the person is choosing an absolute step, not incrementing a read value.
  const defaultStep = textStepDefault(platform);
  const current = step ?? defaultStep;
  const showText = state.controls.includes("text_size");
  const showBold = state.controls.includes("bold");
  return (
    <>
      <NotVerified />
      {showText ? (
        <div className="dt-row">
          <div className="dt-row-label">
            <b>Text size</b>
            <ValueText value={step === null ? null : textStepLabel(step, platform)} />
          </div>
          {canWrite ? (
            <div className="dt-seg" role="group" aria-label="Text size">
              <button
                type="button"
                aria-label="Smaller"
                disabled={busy || current <= 1}
                onClick={() => onChange({ type: "text_size", step: current - 1 })}
              >
                −
              </button>
              <button
                type="button"
                aria-label="Default"
                aria-pressed={step === defaultStep}
                disabled={busy}
                onClick={() => onChange({ type: "text_size", step: defaultStep })}
              >
                Default
              </button>
              <button
                type="button"
                aria-label="Larger"
                disabled={busy || current >= TEXT_STEP_COUNT}
                onClick={() => onChange({ type: "text_size", step: current + 1 })}
              >
                +
              </button>
            </div>
          ) : null}
        </div>
      ) : null}
      {showBold ? (
        <BooleanToolRow
          label="Bold text"
          value={text.bold}
          canWrite={canWrite}
          busy={busy}
          onChange={(on) => onChange({ type: "bold", on })}
        />
      ) : null}
    </>
  );
}
