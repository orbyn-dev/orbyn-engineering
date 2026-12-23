import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { NativeButton, NativeSelect } from "../../../../ui/native";
import { Segmented } from "../../../../ui/Segmented";
import { ModelPickerTrigger } from "../../../thread";
import { PreferenceGroups } from "../../rows/PreferenceRows";
import { SettingGroup, SettingRow } from "../../rows/SettingRow";
import { settingsLabel } from "../../settingsSearch";
import { SourceControlWriting } from "../SourceControlWriting";
import { AgentAttributionControl } from "./AgentAttributionControl";

/** Model picker for PR review guides; empty value means Automatic (inherits utility model). */
function GuideModelControl({
  value,
  save,
  disabled,
  mixed,
}: {
  value: string;
  save(next: string): void;
  disabled: boolean;
  mixed?: boolean;
}) {
  const engines = useWorkspace((state) => state.engines.data) ?? [];
  const modelsByEngine = useModelStore((state) => state.byEngine);
  const installed = engines.filter((engine) => engine.installed);
  const matchingEngine = value
    ? installed.find((engine) => modelsByEngine[engine.id]?.models.some((model) => model.id === value))
    : undefined;
  const representative = matchingEngine ?? installed[0];
  const listedModel = representative && modelsByEngine[representative.id]?.models.some((model) => model.id === value);

  if (!representative) {
    const options = [
      ...(mixed ? [{ value: "__mixed__", label: "Mixed", disabled: true }] : []),
      { value: "", label: "Automatic" },
      ...(value && !mixed ? [{ value, label: value }] : []),
    ];
    return (
      <NativeSelect
        ariaLabel={settingsLabel("source-control-guide-model")}
        value={mixed ? "__mixed__" : value}
        disabled={disabled}
        options={options}
        onChange={save}
      />
    );
  }

  const triggerLabel = mixed ? "Mixed" : !value ? "Automatic" : !listedModel ? value : undefined;
  return (
    <span className="set-inline-control">
      <ModelPickerTrigger
        engines={engines}
        selected={{ engine: representative.id, model: value || null }}
        disabled={disabled}
        triggerLabel={triggerLabel}
        showUnmanaged={false}
        onPick={(choice) => save(choice.model ?? "")}
      />
      {(value || mixed) ? (
        <NativeButton size="sm" variant="ghost" disabled={disabled} onClick={() => save("")}>
          Automatic
        </NativeButton>
      ) : null}
    </span>
  );
}

export function GitPrsTab() {
  const inApp = useUi((state) => state.pullLinksInApp);
  const setPrefs = useUi((state) => state.setPrefs);

  return (
    <>
      <SourceControlWriting />
      <AgentAttributionControl />
      <PreferenceGroups
        groups={[
          {
            title: "",
            rows: [
              {
                key: "auto_pull",
                title: settingsLabel("source-control-automatic-pull"),
                description: "Keep tracked branches up to date in the background",
              },
            ],
          },
        ]}
      />
      <PreferenceGroups
        groups={[
          {
            title: "Pull requests",
            rows: [
              {
                key: "pull_request_merge_method",
                title: settingsLabel("source-control-merge-method"),
                options: [
                  { value: "", label: "Ask" },
                  { value: "merge", label: "Merge" },
                  { value: "squash", label: "Squash" },
                  { value: "rebase", label: "Rebase" },
                ],
              },
              {
                key: "poll_pull_requests",
                title: settingsLabel("source-control-poll-pull-requests"),
                description: "Check linked pull requests in the background every two minutes.",
              },
            ],
          },
        ]}
      />
      <SettingGroup>
        <SettingRow
          title={settingsLabel("source-control-open-pull-request-links-here")}
          description="In the Pull requests page, or on the host"
          note="This device"
        >
          <Segmented
            label="Open pull request links here"
            value={inApp ? "app" : "host"}
            options={[
              { value: "app", label: "In the app" },
              { value: "host", label: "On the host" },
            ]}
            onChange={(next) => setPrefs({ pullLinksInApp: next === "app" })}
          />
        </SettingRow>
      </SettingGroup>
      <PreferenceGroups
        groups={[
          {
            title: "Review guides",
            rows: [
              {
                key: "review_guides_enabled",
                title: settingsLabel("source-control-review-guides"),
                description: "An agent writes a walkthrough for each pull request",
              },
              {
                key: "review_guide_instructions",
                title: settingsLabel("source-control-guide-instructions"),
                description: "What the guide should cover",
                multiline: true,
                showWhen: (valueOf) => valueOf("review_guides_enabled") === true,
              },
              {
                key: "review_guide_model",
                title: settingsLabel("source-control-guide-model"),
                description: "Model used to write review guides. Automatic inherits your utility model.",
                showWhen: (valueOf) => valueOf("review_guides_enabled") === true,
                render: (value, save, control) => (
                  <GuideModelControl
                    value={typeof value === "string" ? value : ""}
                    save={save}
                    disabled={control.disabled}
                    mixed={control.mixed}
                  />
                ),
              },
            ],
          },
        ]}
      />
    </>
  );
}
