import { Pill } from "../../../ui/controls";
import type { DeviceToolChange, DeviceToolsState, PushOutcome, ToolControl } from "../toolsApi";

/** Every pane gets the one read, the one busy guard and whether this page may send a Person write at all. */
export interface PaneProps {
  state: DeviceToolsState;
  platform: "android" | "ios";
  busy: boolean;
  canWrite: boolean;
  onChange(change: DeviceToolChange): void;
}

export interface PushProps extends PaneProps {
  onSendPush(app: string, payload: string): Promise<PushOutcome>;
}

/** A control the device did not list is hidden, never disabled (`DeviceToolsState.controls`). */
export const hasControl = (state: DeviceToolsState, control: ToolControl): boolean => state.controls.includes(control);

/** Every drawer tab draws the same line above its controls: nothing has been seen on a real device yet. */
export function NotVerified() {
  return (
    <div className="dt-verify">
      <Pill>Not verified</Pill>
      <span>Not seen on a real device yet</span>
    </div>
  );
}

export function Switch({ label, on, disabled, title, onChange }: {
  label: string;
  on: boolean;
  disabled?: boolean;
  title?: string;
  onChange(on: boolean): void;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      className="dev-switch"
      disabled={disabled}
      title={title}
      onClick={() => onChange(!on)}
    >
      <span className="dev-switch-knob" aria-hidden />
    </button>
  );
}

/** The muted current value. A field the service could not read is `null` and reads Unknown, never a guess. */
export function ValueText({ value }: { value: string | null }) {
  return <small className="dt-value">{value ?? "Unknown"}</small>;
}

export const onOff = (value: boolean | null | undefined): string | null =>
  value === null || value === undefined ? null : value ? "On" : "Off";

export const modeLabel = (mode: "light" | "dark" | null): string | null =>
  mode === null ? null : mode === "dark" ? "Dark" : "Light";
