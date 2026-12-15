import { useId, useState } from "react";
import { NativeSelect, ToggleSwitch } from "../../../ui/native";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { settingsLabel } from "../settingsSearch";

interface WritingStyle {
  mode: "repo_conventions" | "conventional_commits" | "custom";
  custom_instructions: string;
  follow_templates: boolean;
}

export function WritingStyleControl({ value, save, mixed = false }: { value: unknown; save(value: WritingStyle): void; mixed?: boolean }) {
  const stored = (value && typeof value === "object" ? value : {}) as Partial<WritingStyle>;
  const [style, setStyle] = useState<WritingStyle>({ mode: stored.mode ?? "repo_conventions",
    custom_instructions: stored.custom_instructions ?? "", follow_templates: stored.follow_templates ?? true });
  const mixedLabelId = useId();
  const change = (next: WritingStyle) => { setStyle(next); save(next); };
  const options = [
    ...(mixed ? [{ value: "mixed", label: "Mixed", disabled: true }] : []),
    { value: "repo_conventions", label: "Repository conventions" },
    { value: "conventional_commits", label: "Conventional Commits" },
    { value: "custom", label: "Custom instructions" },
  ];
  return <div className="sc-writing">
    <NativeSelect
      ariaLabel="Source control writing style"
      value={mixed ? "mixed" : style.mode}
      options={options}
      onChange={(next) => change({ ...style, mode: next as WritingStyle["mode"] })}
    />
    {style.mode === "custom" && !mixed ? <textarea aria-label="Custom source control writing instructions" rows={3} maxLength={8000}
      value={style.custom_instructions} onChange={(event) => setStyle({ ...style, custom_instructions: event.target.value })}
      onBlur={() => save(style)} /> : null}
    {mixed ? (
      <div className="native-toggle-row">
        <div className="native-toggle-copy">
          <span id={mixedLabelId} className="native-toggle-label">Follow change request templates</span>
        </div>
        <button
          type="button"
          role="switch"
          aria-labelledby={mixedLabelId}
          aria-checked="mixed"
          className="native-toggle-track"
          data-checked="mixed"
          onClick={() => change({ ...style, follow_templates: true })}
        >
          <span className="native-toggle-thumb" aria-hidden="true" />
        </button>
      </div>
    ) : (
      <ToggleSwitch
        checked={style.follow_templates}
        onChange={(checked) => change({ ...style, follow_templates: checked })}
        label="Follow change request templates"
      />
    )}
  </div>;
}

export function SourceControlWriting() {
  return <PreferenceGroups groups={[{ title: "", rows: [{ key: "source_control_writing_style", title: settingsLabel("source-control-writing-style"),
    description: "How generated commit messages read",
    render: (value, save, control) => <WritingStyleControl value={value} mixed={control.mixed} save={save} />,
  }] }]} />;
}
