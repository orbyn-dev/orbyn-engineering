import { hasControl, modeLabel, NotVerified, onOff, Switch, ValueText, type PaneProps } from "./ToolsShared";
import { textStepDefault, textStepLabel, textStepName, TEXT_STEP_COUNT } from "./textSteps";

export function AppearancePane({ state, busy, canWrite, onChange }: PaneProps) {
  const appearance = state.appearance;
  return (
    <>
      <NotVerified />
      {hasControl(state, "appearance") ? (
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
      {hasControl(state, "increase_contrast") ? (
        <div className="dt-row">
          {canWrite ? (
            <Switch
              className="dt-toggle"
              label="Increase contrast"
              description={onOff(appearance.increase_contrast) ?? "Unknown"}
              on={appearance.increase_contrast ?? false}
              disabled={busy}
              onChange={(on) => onChange({ type: "increase_contrast", on })}
            />
          ) : (
            <div className="dt-row-label">
              <b>Increase contrast</b>
              <ValueText value={onOff(appearance.increase_contrast)} />
            </div>
          )}
        </div>
      ) : null}
      {hasControl(state, "reduce_motion") ? (
        <div className="dt-row">
          {canWrite ? (
            <Switch
              className="dt-toggle"
              label="Reduce motion"
              description={onOff(appearance.reduce_motion) ?? "Unknown"}
              on={appearance.reduce_motion ?? false}
              disabled={busy}
              onChange={(on) => onChange({ type: "reduce_motion", on })}
            />
          ) : (
            <div className="dt-row-label">
              <b>Reduce motion</b>
              <ValueText value={onOff(appearance.reduce_motion)} />
            </div>
          )}
        </div>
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
  const showText = hasControl(state, "text_size");
  const showBold = hasControl(state, "bold");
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
        <div className="dt-row">
          {canWrite ? (
            <Switch
              className="dt-toggle"
              label="Bold text"
              description={onOff(text.bold) ?? "Unknown"}
              on={text.bold ?? false}
              disabled={busy}
              onChange={(on) => onChange({ type: "bold", on })}
            />
          ) : (
            <div className="dt-row-label">
              <b>Bold text</b>
              <ValueText value={onOff(text.bold)} />
            </div>
          )}
        </div>
      ) : null}
    </>
  );
}
