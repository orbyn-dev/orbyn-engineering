import { useEffect, type ReactNode } from "react";
import { Dialog } from "../../ui/Dialog";
import { NativeButton, StatusPill } from "../../ui/native";
import { useUi } from "../../product/state/ui";
import { useSnapshot } from "./runtime";
import { SnapshotDraftChip, SnapshotWorks } from "./SnapshotChip";
import { shortcutKeys, shortcutText, SNAPSHOT_ACCESSIBILITY_SETUP_AVAILABLE, SNAPSHOT_SETUP_AVAILABLE } from "./types";
import "./snapshot.css";

const Waiting = () => <span className="snapshot-waiting"><i className="spin" aria-label="Waiting" />Waiting</span>;

function Row({ title, description, children }: { title: string; description: string; children?: ReactNode }) {
  return (
    <div className="snapshot-setup-row">
      <div><b>{title}</b><small>{description}</small></div>
      <div className="snapshot-setup-control">{children}</div>
    </div>
  );
}

/** The setup dialog (H34): it opens System Settings and reads the answer back; it never grants anything itself. */
export function SnapshotSetupDialog() {
  const open = useSnapshot((state) => state.setupOpen);
  const state = useSnapshot((state) => state.state);
  const focus = useSnapshot((state) => state.setupFocus);
  const waitingFor = useSnapshot((state) => state.waitingFor);
  const worked = useSnapshot((state) => state.testCaptureWorked);
  const testDraft = useSnapshot((state) => state.testDraft);
  const clearTestDraft = useSnapshot((state) => state.clearTestDraft);
  const removeTestText = useSnapshot((state) => state.removeTestText);
  const discard = useSnapshot((state) => state.discard);
  const action = useSnapshot((state) => state.setupAction);
  const test = useSnapshot((state) => state.testCapture);
  const close = useSnapshot((state) => state.closeSetup);
  const refresh = useSnapshot((state) => state.refreshState);
  const chord = useUi((user) => user.snapshotShortcut);
  const setPrefs = useUi((user) => user.setPrefs);
  const platform = state?.platform;
  const screenRecording = state?.permissions.screen_recording ?? false;
  const waitingForScreen = waitingFor === "screen_recording" && !screenRecording;

  useEffect(() => {
    if (!open || platform !== "macos" || !waitingForScreen) return;
    const timer = setInterval(() => {
      if (!document.hidden) void refresh();
    }, 2000);
    return () => clearInterval(timer);
  }, [open, platform, waitingForScreen, refresh]);

  useEffect(() => {
    if (!open) return;
    const read = () => void refresh();
    window.addEventListener("focus", read);
    return () => window.removeEventListener("focus", read);
  }, [open, refresh]);

  if (!SNAPSHOT_SETUP_AVAILABLE || !open || !state || !state.supported) return null;
  const mac = state.platform === "macos";
  const accessibility = state.permissions.accessibility;
  const waitingForAccess = waitingFor === "accessibility" && !accessibility;
  const keys = shortcutKeys(chord, state.platform);
  const testBlocked = mac && !screenRecording;

  return (
    <Dialog
      title="Set up Snap Shot"
      onClose={close}
      footer={(
        <>
          {mac && SNAPSHOT_ACCESSIBILITY_SETUP_AVAILABLE && focus === "accessibility" ? <NativeButton onClick={() => { setPrefs({ snapshotIncludeAccessibility: false }); close(); }}>Turn off the text</NativeButton> : null}
          {mac ? <NativeButton onClick={close}>Not now</NativeButton> : null}
          {mac ? <NativeButton variant="primary" disabled={waitingForScreen || waitingForAccess} onClick={close}>Done</NativeButton> : <NativeButton variant="primary" onClick={close}>Done</NativeButton>}
        </>
      )}
    >
      <p className="snapshot-setup-intro">Snap Shot captures the window in front of Orbyn and adds it to your draft.</p>
      {mac ? (
        <>
          <Row
            title="Screen Recording"
            description={screenRecording
              ? "Granted by macOS"
              : waitingForScreen
                ? "Enable Orbyn in System Settings › Privacy & Security."
                : "Required to capture windows."}
          >
            {screenRecording ? <StatusPill tone="done" label="Granted" /> : waitingForScreen ? <Waiting /> : (
              <>
                <StatusPill tone="idle" label="Not granted" />
                <NativeButton variant="primary" size="sm" onClick={() => void action("allow_screen_recording")}>Allow Screen Recording</NativeButton>
              </>
            )}
          </Row>
          {SNAPSHOT_ACCESSIBILITY_SETUP_AVAILABLE ? (
            <Row
              title="Accessibility"
              description={accessibility
                ? "Granted by macOS"
                : waitingForAccess
                  ? "Enable Orbyn in System Settings › Accessibility."
                  : "Optional — includes window text."}
            >
              {accessibility ? <StatusPill tone="done" label="Granted" /> : waitingForAccess ? <Waiting /> : (
                <>
                  <StatusPill tone="idle" label="Not granted" />
                  <NativeButton size="sm" onClick={() => void action("allow_accessibility")}>Allow Accessibility</NativeButton>
                </>
              )}
            </Row>
          ) : null}
          <Row title="Shortcut" description={state.shortcut_registered ? `${shortcutText(chord, state.platform)} is registered.` : state.shortcut_message ?? "The shortcut is not registered."}>
            <span className="pb-keys">{keys.map((key) => <kbd key={`${key.aria}-${key.label}`}>{key.label}</kbd>)}</span>
            {!state.shortcut_registered ? <NativeButton size="sm" onClick={() => void action("retry_shortcut")}>Try again</NativeButton> : null}
          </Row>
          <Row
            title="Test capture"
            description={worked
              ? "Capture worked. Captures attach directly to your draft."
              : testBlocked
                ? "Available once Screen Recording is allowed."
                : "Captures the window behind Orbyn as a draft."}
          >
            {worked ? <SnapshotWorks /> : null}
            <NativeButton size="sm" disabled={testBlocked} onClick={() => void test()}>{worked ? "Test again" : "Test capture"}</NativeButton>
          </Row>
          {!screenRecording ? (
            <p className="snapshot-setup-note">Restart Orbyn after enabling in System Settings.</p>
          ) : null}
        </>
      ) : (
        <>
          <Row title="Permission" description="No permission required on Windows."><StatusPill tone="idle" label="Not verified" /></Row>
          <Row title="Capture border" description="Windows may draw a capture border." />
          <Row title="Shortcut" description={state.shortcut_registered ? `${shortcutText(chord, state.platform)} is registered.` : state.shortcut_message ?? "The shortcut is not registered."}>
            <span className="pb-keys">{keys.map((key) => <kbd key={`${key.aria}-${key.label}`}>{key.label}</kbd>)}</span>
            {!state.shortcut_registered ? <NativeButton size="sm" onClick={() => void action("retry_shortcut")}>Try again</NativeButton> : null}
          </Row>
          <Row title="Accessibility text" description="Unavailable on Windows — image only." />
          <Row
            title="Test capture"
            description={worked ? "Capture worked. Captures attach directly to your draft." : "Captures the window behind Orbyn as a draft."}
          >
            {worked ? <SnapshotWorks /> : null}
            <NativeButton size="sm" onClick={() => void test()}>{worked ? "Test again" : "Test capture"}</NativeButton>
          </Row>
        </>
      )}
      {testDraft ? (
        <SnapshotDraftChip
          name={testDraft.name}
          preview={testDraft.preview}
          source={testDraft.source}
          onRemove={() => {
            void discard(testDraft.captureId);
            clearTestDraft();
          }}
          onRemoveText={removeTestText}
        />
      ) : null}
    </Dialog>
  );
}
