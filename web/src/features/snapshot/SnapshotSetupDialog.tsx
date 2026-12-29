import { navigate } from "../../product/state/route";
import { useEffect, type ReactNode } from "react";
import { Dialog } from "../../ui/Dialog";
import { NativeButton, StatusPill } from "../../ui/native";
import { useUi } from "../../product/state/ui";
import { useSnapshot } from "./runtime";
import { SnapshotDraftChip, SnapshotWorks } from "./SnapshotChip";
import { SHORTCUT_FALLBACK, shortcutKeys, shortcutText } from "./types";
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
  const waitingFor = useSnapshot((state) => state.waitingFor);
  const worked = useSnapshot((state) => state.testCaptureWorked);
  const testDraft = useSnapshot((state) => state.testDraft);
  const removeTestText = useSnapshot((state) => state.removeTestText);
  const discard = useSnapshot((state) => state.discard);
  const action = useSnapshot((state) => state.setupAction);
  const test = useSnapshot((state) => state.testCapture);
  const close = useSnapshot((state) => state.closeSetup);
  const refresh = useSnapshot((state) => state.refreshState);
  const chord = useUi((user) => user.snapshotShortcut);
  const platform = state?.platform;
  const screenRecording = state?.permissions.screen_recording ?? false;
  const accessibility = state?.permissions.accessibility ?? false;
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

  if (!open || !state || !state.supported) return null;
  const mac = state.platform === "macos";
  const keys = shortcutKeys(chord, state.platform);
  const testBlocked = mac && !screenRecording;
  const shortcutStatus = state.shortcut_registered
    ? `${shortcutText(chord, state.platform)} is registered.`
    : `${state.shortcut_message ?? "The shortcut is not registered."} ${SHORTCUT_FALLBACK}`;

  return (
    <Dialog
      title="Set up Point and Chat"
      onClose={close}
      footer={(
        <>
          {mac ? <NativeButton onClick={close}>Not now</NativeButton> : null}
          {mac ? <NativeButton variant="primary" disabled={waitingForScreen} onClick={close}>Done</NativeButton> : <NativeButton variant="primary" onClick={close}>Done</NativeButton>}
        </>
      )}
    >
      <p className="snapshot-setup-intro">Click a window or drag around an area. Your selection goes into a draft.</p>
      {mac ? (
        <>
          <Row
            title="Screen Recording"
            description={screenRecording
              ? "Granted by macOS"
              : waitingForScreen
                ? "Enable Orbyn in System Settings › Privacy & Security."
                : "Required to capture a window or area."}
          >
            {screenRecording ? <StatusPill tone="done" label="Granted" /> : (
              <>
                {waitingForScreen ? <Waiting /> : <StatusPill tone="idle" label="Not granted" />}
                <NativeButton variant="primary" size="sm" onClick={() => void action("allow_screen_recording")}>Open System Settings</NativeButton>
                {waitingForScreen ? <NativeButton size="sm" onClick={() => void refresh()}>Check again</NativeButton> : null}
              </>
            )}
          </Row>
          <Row
            title="Optional text"
            description={accessibility
              ? "macOS Accessibility is enabled. You can include window text in Settings."
              : "Unavailable because macOS Accessibility is not enabled for Orbyn. You can skip this — selections still capture images, or enable Orbyn in System Settings › Privacy & Security › Accessibility."}
          >
            <StatusPill tone={accessibility ? "done" : "idle"} label={accessibility ? "Available" : "Optional"} />
          </Row>
        </>
      ) : (
        <>
          <Row title="Permission" description="No permission required on Windows."><StatusPill tone="idle" label="Not verified" /></Row>
          <Row title="Capture border" description="Windows may draw a capture border." />
          <Row title="Accessibility text" description="Unavailable on Windows — image only." />
        </>
      )}
      <Row title="Shortcut" description={shortcutStatus}>
        <span className="pb-keys">{keys.map((key) => <kbd key={key.aria}>{key.label}</kbd>)}</span>
        {!state.shortcut_registered ? (
          <>
            <NativeButton size="sm" onClick={() => {
              close();
              navigate({ name: "plugins", plugin: "snap_shot" });
            }}>Change shortcut</NativeButton>
            <NativeButton size="sm" onClick={() => void action("retry_shortcut")}>Try again</NativeButton>
          </>
        ) : null}
      </Row>
      <Row
        title="Test selection"
        description={worked
          ? "Your test stays on this device."
          : testBlocked
            ? "Available once Screen Recording is allowed."
            : "Try a selection without sending it."}
      >
        {worked ? <SnapshotWorks /> : null}
        <NativeButton size="sm" disabled={testBlocked} onClick={() => void test()}>{worked ? "Try again" : "Test selection"}</NativeButton>
      </Row>
      {testBlocked && state.message && /restart|relaunch/i.test(state.message) ? (
        <p className="snapshot-setup-note">{state.message}</p>
      ) : null}
      {testDraft ? (
        <SnapshotDraftChip
          key={testDraft.captureId}
          disposable
          name={testDraft.name}
          preview={testDraft.preview}
          source={testDraft.source}
          onRemove={() => {
            void discard(testDraft.captureId);
          }}
          onRemoveText={removeTestText}
        />
      ) : null}
    </Dialog>
  );
}
