import type { PermissionMode } from "../../../api/types";
import { ACCESS } from "../../../product/composer/access";
import { useUi } from "../../../product/state/ui";
import { NativeSelect } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { HistoryImport } from "../maintenance/HistoryImport";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { ScopeSentence } from "../rows/ScopeSentence";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";
import { Toggle } from "./parts";

const MOD = typeof navigator !== "undefined" && /mac/i.test(navigator.platform) ? "⌘" : "Ctrl";

const AFTER_DAYS: { value: number | null; label: string }[] = [
  { value: null, label: "Never" },
  { value: 1, label: "After 1 day" },
  { value: 3, label: "After 3 days" },
  { value: 7, label: "After 7 days" },
  { value: 30, label: "After 30 days" },
];

const accessDescription = (mode: unknown) =>
  typeof mode === "string" && mode in ACCESS
    ? ACCESS[mode as PermissionMode].description
    : "How much freedom agents get before asking you.";

export function ChatSection({ hideAccessControls = false }: { hideAccessControls?: boolean } = {}) {
  const wordWrap = useUi((state) => state.wordWrap);
  const chatWidth = useUi((state) => state.chatWidth);
  const sendShortcut = useUi((state) => state.sendShortcut);
  const followUpBehavior = useUi((state) => state.followUpBehavior);
  const contextMeter = useUi((state) => state.contextMeter);
  const proactive = useUi((state) => state.proactivePanels);
  const setPrefs = useUi((state) => state.setPrefs);

  return (
    <>
      <SettingGroup title="Composer & reading (this device)">
        <SettingRow title={settingsLabel("chat-chat-width")} description="How wide messages stretch across the screen.">
          <Segmented
            label="Chat width"
            value={chatWidth}
            options={[
              { value: "comfortable", label: "Comfortable" },
              { value: "wide", label: "Wide" },
              { value: "full", label: "Full" },
            ]}
            onChange={(next) => setPrefs({ chatWidth: next })}
          />
        </SettingRow>
        <SettingRow title={settingsLabel("chat-send-shortcut")} description="What sends a message">
          <NativeSelect
            ariaLabel="Send shortcut"
            value={sendShortcut}
            options={[
              { value: "enter", label: "Enter" },
              { value: "mod-enter-multiline", label: `${MOD} Enter when the message has several lines` },
              { value: "mod-enter", label: `${MOD} Enter` },
            ]}
            onChange={(next) => setPrefs({ sendShortcut: next as "enter" | "mod-enter-multiline" | "mod-enter" })}
          />
        </SettingRow>
        <SettingRow title={settingsLabel("chat-enter-while-running")} description="Steer sends it into the turn that is running.">
          <NativeSelect
            ariaLabel="Enter while running"
            value={followUpBehavior}
            options={[
              { value: "queue", label: "Queues the message" },
              { value: "steer", label: "Steers the running turn" },
            ]}
            onChange={(next) => setPrefs({ followUpBehavior: next as "queue" | "steer" })}
          />
        </SettingRow>
        <Toggle
          title={settingsLabel("chat-word-wrap")}
          description="Wrap long lines in code"
          on={wordWrap}
          set={(on) => setPrefs({ wordWrap: on })}
        />
        <Toggle
          title={settingsLabel("chat-context-window-indicator")}
          description="Shows how full the context is, as a circle in the composer."
          on={contextMeter}
          set={(on) => setPrefs({ contextMeter: on })}
        />
      </SettingGroup>

      <ScopeSentence />
      <PreferenceGroups
        groups={[
          ...(!hideAccessControls ? [{
            title: "New threads & access",
            rows: [
              {
                key: "default_permission_mode",
                title: settingsLabel("chat-default-access-mode"),
                describe: (valueOf: (key: string) => unknown) => accessDescription(valueOf("default_permission_mode")),
                options: [
                  { value: "supervised", label: "Supervised" },
                  { value: "auto_edits", label: "Auto-accept edits" },
                  { value: "auto", label: "Auto" },
                  { value: "full_access", label: "Full access" },
                ],
              },
              {
                key: "default_thread_env_mode",
                title: settingsLabel("chat-new-threads-start-in"),
                description: "Work in your current folder, or in an isolated copy (worktree).",
                options: [
                  { value: "local", label: "Current checkout" },
                  { value: "worktree", label: "A new worktree" },
                ],
              },
            ],
          }] : []),
          {
            title: "Thread lifecycle",
            rows: [
              {
                key: "auto_thread_titles",
                title: settingsLabel("chat-name-new-threads"),
                description: "From the first message",
              },
              {
                key: "project_title_instructions",
                title: "Title instructions",
                description: "How a thread’s name is written",
                multiline: true,
                showWhen: (valueOf) => valueOf("auto_thread_titles") !== false,
              },
              {
                key: "auto_settle_after_days",
                title: settingsLabel("chat-settle-idle-threads"),
                description: "Move a thread out of the way after it has been idle",
                options: AFTER_DAYS.map((entry) => ({
                  value: entry.value === null ? "" : String(entry.value),
                  label: entry.label,
                })),
                parse: (value) => (value === "" ? null : Number(value)),
              },
              {
                key: "auto_settle_on_merge",
                title: settingsLabel("chat-settle-on-merge"),
                description: "When its pull request merges",
              },
              {
                key: "auto_settle_keep_pull_requests",
                title: settingsLabel("chat-keep-pull-requests"),
                description: "Never settle a thread whose pull request is still open",
                disabledWhen: (rowOf) => {
                  const settle = rowOf("auto_settle_after_days");
                  return Boolean(settle && (!settle.mixed ? settle.value == null : settle.members.every((member) => member.view.value == null)));
                },
              },
              {
                key: "snooze_limited_threads",
                title: settingsLabel("chat-snooze-until-limits-reset"),
                description: "Hide a thread from active lists until its provider usage limit resets.",
              },
              {
                key: "auto_resume_limited_threads",
                title: settingsLabel("chat-resume-after-usage-limits"),
                description: "Continue a paused thread automatically once its provider usage limit resets.",
              },
            ],
          },
        ]}
      />

      <AdvancedGroup id="chat-advanced" label="Advanced">
        <SettingGroup>
          <Toggle
            title={settingsLabel("chat-open-changes-after-large-turns")}
            description="Opens the Changes panel by itself"
            note="This device"
            on={proactive}
            set={(on) => setPrefs({ proactivePanels: on })}
          />
        </SettingGroup>
        <PreferenceGroups
          groups={[
            {
              title: "",
              rows: [
                {
                  key: "context_recovery_host_trigger",
                  title: settingsLabel("chat-recover-context"),
                  description: "Compact a finished thread automatically when the host finds its context nearly full",
                },
              ],
            },
          ]}
        />
        <HistoryImport inSettings />
      </AdvancedGroup>
    </>
  );
}
