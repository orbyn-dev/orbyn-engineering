import { settingsLabel } from "../settingsSearch";
import { useUi } from "../../../product/state/ui";
import { NativeSelect } from "../../../ui/native";
import { Segmented } from "../../../ui/Segmented";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { Toggle } from "./parts";

const MOD = typeof navigator !== "undefined" && /mac/i.test(navigator.platform) ? "⌘" : "Ctrl";

export function ChatSection() {
  const math = useUi((state) => state.mathRendering);
  const wordWrap = useUi((state) => state.wordWrap);
  const chatWidth = useUi((state) => state.chatWidth);
  const timestampFormat = useUi((state) => state.timestampFormat);
  const sendShortcut = useUi((state) => state.sendShortcut);
  const followUpBehavior = useUi((state) => state.followUpBehavior);
  const persistent = useUi((state) => state.persistentComposerContext);
  const contextMeter = useUi((state) => state.contextMeter);
  const proactive = useUi((state) => state.proactivePanels);
  const skillsInSlash = useUi((state) => state.skillsInSlashMenu);
  const setPrefs = useUi((state) => state.setPrefs);
  return (
    <>
      <SettingGroup>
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
        <SettingRow title={settingsLabel("chat-while-a-turn-runs-enter")} description="Steer sends it into the turn that is running.">
          <NativeSelect
            ariaLabel="While a turn runs, Enter"
            value={followUpBehavior}
            options={[
              { value: "queue", label: "Queues the message" },
              { value: "steer", label: "Steers the running turn" },
            ]}
            onChange={(next) => setPrefs({ followUpBehavior: next as "queue" | "steer" })}
          />
        </SettingRow>
      </SettingGroup>
      <PreferenceGroups groups={[{ title: "", rows: [
        { key: "response_streaming_mode", title: settingsLabel("chat-show-answers"),
          description: "Stream replies paragraph by paragraph, or show once finished.",
          options: [
            { value: "paragraph", label: "By paragraph" },
            { value: "turn", label: "When the turn ends" },
          ] },
        { key: "default_permission_mode", title: settingsLabel("chat-default-access-mode"),
          description: "How much freedom agents get before asking you.",
          options: [
            { value: "supervised", label: "Supervised" },
            { value: "auto_edits", label: "Auto-accept edits" },
            { value: "auto", label: "Auto" },
            { value: "full_access", label: "Full access" },
          ] },
      ] }]} />
      <AdvancedGroup id="chat-more" label="More chat">
        <SettingGroup>
          <Toggle title={settingsLabel("chat-math-rendering")} on={math} set={(on) => setPrefs({ mathRendering: on })} />
          <SettingRow title={settingsLabel("chat-timestamp-format")}>
            <Segmented
              label="Timestamp format"
              value={timestampFormat}
              options={[
                { value: "locale", label: "System default" },
                { value: "12-hour", label: "12-hour" },
                { value: "24-hour", label: "24-hour" },
              ]}
              onChange={(next) => setPrefs({ timestampFormat: next })}
            />
          </SettingRow>
          <Toggle title={settingsLabel("chat-word-wrap")} description="Wrap long lines in code" on={wordWrap} set={(on) => setPrefs({ wordWrap: on })} />
          <Toggle title={settingsLabel("chat-keep-checkout-and-branch-visible")} description="In the composer’s context line" on={persistent} set={(on) => setPrefs({ persistentComposerContext: on })} />
          <Toggle title={settingsLabel("chat-context-window-indicator")} description="Shows how full the context is, as a circle in the composer." on={contextMeter} set={(on) => setPrefs({ contextMeter: on })} />
          <Toggle title={settingsLabel("chat-show-skills-in-the-slash-menu")} description="List installed skills when you type / in chat." on={skillsInSlash} set={(on) => setPrefs({ skillsInSlashMenu: on })} />
          <Toggle title={settingsLabel("chat-open-changes-after-large-turns")} description="Opens the Changes panel by itself" on={proactive} set={(on) => setPrefs({ proactivePanels: on })} />
        </SettingGroup>
        <PreferenceGroups groups={[{ title: "", rows: [
          { key: "warm_next_turn", title: settingsLabel("chat-warm-next-turn"),
            description: "Start the next Claude process early after a turn finishes. A process you never use still runs Claude’s launch hooks and MCP servers." },
        ] }]} />
      </AdvancedGroup>
      <p className="set-grp">Idle threads and limits</p>
      <PreferenceGroups
        groups={[
          {
            title: "",
            rows: [
              { key: "snooze_limited_threads", title: settingsLabel("chat-snooze-until-limits-reset") },
              { key: "auto_resume_limited_threads", title: settingsLabel("chat-resume-after-usage-limits") },
            ],
          },
        ]}
      />
    </>
  );
}
