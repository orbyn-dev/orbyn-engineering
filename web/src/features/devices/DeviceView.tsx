import { Camera, ChevronLeft, FoldHorizontal, House, Loader2, Power, RotateCw, SlidersHorizontal, Square, UnfoldHorizontal } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode, type Ref } from "react";
import { ApiFailure } from "../../api/client";
import { useAsync } from "../../lib/useAsync";
import { IconButton } from "../../ui/controls";
import { Dialog } from "../../ui/Dialog";
import { NativeButton } from "../../ui/native";
import { devicesApi, useApiVersion } from "./api";
import { HINGE_MAX, HINGE_MIN, type ButtonName, type Device, type DeviceAction, type HingePreset } from "./contract";
import { useDeviceAgent } from "./agent/useDeviceAgent";
import { clampAngle, controlsFor, crashedNumbers, frozenSentence, hingeLabel, nextOrientation, orientationLabel, plain, postureLabel, screenshotSrc, stateLabel } from "./model";
import { whenLiveIdle } from "./liveStream";
import { fraction, useLiveScreen } from "./useLiveScreen";
import { devicesLivePlannedApi, restartLabel, usePlannedApiVersion, type DeviceAgentState, type DevicePoint, type DevicePointerInput } from "./planned";
import { DeviceToolsButton } from "./tools/DeviceTools";

const PRESETS: readonly { preset: HingePreset; label: string }[] = [{ preset: "closed", label: "Closed" }, { preset: "half_open", label: "Half open" }, { preset: "open", label: "Open" }];
/** The live screen is a device pixel stream; a press shorter than this fraction of the screen is a tap, not a swipe. */
const TAP_SLOP = 0.02;

interface Failure { text: string; again(): void }
interface Ring { x: number; y: number; id: number }
interface Touch { pointer: number; x: number; y: number; at: number }

const readout = (device: Device): string | null => {
  if (!device.fold) return null;
  const { posture, hinge_angle } = device.fold;
  return typeof hinge_angle === "number" ? `${postureLabel(posture)} · ${hingeLabel(hinge_angle)}` : postureLabel(posture);
};

/**
 * One device's bar, stage and toolbar. It reads its own `GET /api/devices/{id}` and draws only the actions the
 * service lists. A `device_not_found` on that read or on a write tells the panel the device is gone. The live screen
 * polls the built `frame` action and its touch and typing send the built actions; Record is the one Planned control,
 * and the tools drawer (H26) reads its real routes. The dev-only mock supplies the preview's frames.
 * `initialTyping` and `initialText` are used by the dev preview to open the typing frame; the app never passes them.
 */
export function DeviceView({ device, onChanged, onGone, onRestart, initialTyping = false, initialText = "" }: {
  device: Device;
  onChanged(device: Device): void;
  onGone(id: string, message?: string): void;
  onRestart(): void;
  initialTyping?: boolean;
  initialText?: string;
}) {
  const seen = useApiVersion();
  const plannedSeen = usePlannedApiVersion();
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [shot, setShot] = useState<{ id: string; src: string } | null>(null);
  const viewingShot = shot?.id === device.id && device.state === "booted";
  const [hingeOpen, setHingeOpen] = useState(false);
  const [draft, setDraft] = useState(90);
  const hingeTriggerRef = useRef<HTMLButtonElement>(null);
  const hingePanelRef = useRef<HTMLDivElement>(null);
  const hingeSliderRef = useRef<HTMLInputElement>(null);
  const restoreHingeFocusRef = useRef(false);
  const startedInHingeRef = useRef(false);
  const [plannedAgent, setAgent] = useState<DeviceAgentState | null>(null);
  const held = useDeviceAgent(device.id);
  const agent = held.state ?? plannedAgent;
  const [agentWorking, setAgentWorking] = useState(false);
  const [typing, setTyping] = useState(initialTyping);
  const [typed, setTyped] = useState(initialText);
  const [typingBusy, setTypingBusy] = useState(false);
  const [typingFailure, setTypingFailure] = useState("");
  const [ring, setRing] = useState<Ring | null>(null);
  const touch = useRef<Touch | null>(null);
  const wheelAt = useRef(0);
  /** Set before React renders `busy`, so the live poll stops before a write of this view starts. */
  const busyRef = useRef(false);
  const ringTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const gone = useRef(false);
  const answered = useRef(false);
  const detail = useAsync(`device:${seen}:${device.id}`, (signal) => devicesApi().detail(device.id, signal));
  const angle = device.fold?.hinge_angle ?? null;
  useEffect(() => { setDraft(clampAngle(angle ?? 90)); }, [angle, device.id]);
  useEffect(() => { setFailure(null); setHingeOpen(false); gone.current = false; answered.current = false; }, [device.id]);

  // The live screen is the shared hook (`useLiveScreen`): a production read when the detail lists `frame`, a Planned
  // note without it, and the stopped note with Try again after a terminal answer or five failures. The agent state and
  // the typing field reset with the device, as before.
  const { live, streaming, stopped, retry: restartLive } = useLiveScreen(device.id, device.state === "booted" && !viewingShot, {
    paused: () => busyRef.current,
    restartKey: `${initialTyping}|${initialText}|${viewingShot}`,
  });
  useEffect(() => {
    setShot(null);
    touch.current = null;
  }, [device.id, device.state]);
  useEffect(() => {
    if (stopped || viewingShot) {
      setTyping(false);
      setTyped("");
      setTypingFailure("");
      setHingeOpen(false);
      touch.current = null;
    }
  }, [stopped, viewingShot]);
  useEffect(() => {
    setAgent(null);
    setTyping(initialTyping);
    setTyped(initialText);
    setTypingFailure("");
    if (device.state !== "booted") return;
    let alive = true;
    const controller = new AbortController();
    void devicesLivePlannedApi().agentState(device.id, undefined, controller.signal).then(
      (state) => { if (alive) setAgent(state); },
      () => { /* no agent state is the normal production answer */ },
    );
    return () => {
      alive = false;
      controller.abort();
    };
  }, [device.id, device.state, seen, plannedSeen, initialTyping, initialText]);

  useEffect(() => () => { if (ringTimer.current) clearTimeout(ringTimer.current); }, []);

  const detailGone = detail.status === "error" && detail.error.code === "device_not_found";
  useEffect(() => {
    if (!detailGone || gone.current || detail.status !== "error") return;
    gone.current = true;
    onGone(device.id, detail.error.message);
  }, [detailGone, detail, device.id, onGone]);

  const drop = (id: string, message?: string) => {
    if (gone.current) return;
    gone.current = true;
    onGone(id, message);
  };

  const run = async (body: DeviceAction, verb: string): Promise<void> => {
    if (pending.current) return;
    const startedInHinge = hingePanelRef.current?.contains(document.activeElement) ?? false;
    startedInHingeRef.current = startedInHinge;
    pending.current = true;
    busyRef.current = true;
    setBusy(true);
    setFailure(null);
    const fail = (text: string) => setFailure({ text, again: () => { void run(body, verb); } });
    try {
      // The poll is already stopped for new requests; let the frame in flight answer before the write.
      await whenLiveIdle(device.id);
      const result = await devicesApi().act(device.id, body);
      if (typeof result.device === "object" && result.device !== null && result.device.id === device.id) {
        answered.current = true;
        const next = { ...device, ...result.device };
        // The service read the state back: an orientation it did not report is not carried over.
        if (result.device.orientation === undefined) delete next.orientation;
        onChanged(next);
      }
      if (body.type === "screenshot") {
        const src = screenshotSrc(result.image);
        if (src) setShot({ id: device.id, src });
        else fail("The service sent something that is not a usable screenshot.");
      }
      if (body.type === "hinge" || body.type === "hinge_preset" || body.type === "fold" || body.type === "unfold") {
        const active = document.activeElement;
        if (startedInHinge && (active === null || active === document.body || (hingePanelRef.current?.contains(active) ?? false))) {
          restoreHingeFocusRef.current = true;
        }
        setHingeOpen(false);
      }
    } catch (error) {
      if (error instanceof ApiFailure && error.code === "device_not_found") {
        drop(device.id, error.message);
        return;
      }
      const message = error instanceof ApiFailure ? plain(error.message, 200) : "Something went wrong.";
      fail(`Couldn’t ${verb} ${plain(device.name, 40)}. ${message}`);
    } finally {
      startedInHingeRef.current = false;
      pending.current = false;
      busyRef.current = false;
      setBusy(false);
    }
  };

  /** A frozen device is stopped and started again, so the person confirms first; a crashed one is only started. */
  const [confirming, setConfirming] = useState(false);
  const restart = async () => {
    if (pending.current) return;
    pending.current = true;
    busyRef.current = true;
    setBusy(true);
    setFailure(null);
    try {
      await whenLiveIdle(device.id);
      if (device.state === "crashed") await devicesApi().start(device.id);
      else await devicesApi().restart(device.id);
      onRestart();
    } catch (error) {
      const message = error instanceof ApiFailure ? plain(error.message, 200) : "Something went wrong.";
      setFailure({ text: `Couldn’t ${device.state === "crashed" ? "start" : "restart"} ${plain(device.name, 40)}. ${message}`, again: () => { void restart(); } });
    } finally {
      startedInHingeRef.current = false;
      pending.current = false;
      busyRef.current = false;
      setBusy(false);
    }
  };

  const showRing = (point: DevicePoint) => {
    if (ringTimer.current) clearTimeout(ringTimer.current);
    setRing({ ...point, id: Date.now() });
    ringTimer.current = setTimeout(() => {
      ringTimer.current = null;
      setRing(null);
    }, 450);
  };

  const pointAt = (target: Element, clientX: number, clientY: number): DevicePoint => {
    const rect = target.getBoundingClientRect();
    return {
      x: fraction(rect.width > 0 ? (clientX - rect.left) / rect.width : 0.5),
      y: fraction(rect.height > 0 ? (clientY - rect.top) / rect.height : 0.5),
    };
  };

  const readAgent = async () => {
    try {
      const state = await devicesLivePlannedApi().agentState(device.id);
      if (state) setAgent(state);
    } catch {
      // The device still works; the agent chip is best effort like the stream itself.
    }
  };

  const sendPointer = async (input: DevicePointerInput) => {
    setTypingFailure("");
    try {
      const answer = await devicesLivePlannedApi().pointer(device.id, input);
      if (answer === null) setTypingFailure("This device can’t take touch, swipe or scroll yet.");
      else void readAgent();
    } catch (error) {
      setTypingFailure(error instanceof ApiFailure ? `Couldn’t use the screen. ${plain(error.message, 200)}` : "Couldn’t use the screen.");
    }
  };

  const setAgentHold = async (change: "take_over" | "hand_back") => {
    if (agentWorking) return;
    setAgentWorking(true);
    setTypingFailure("");
    try {
      if (held.state) {
        const refused = await held.setPaused(change === "take_over");
        if (refused !== null) setTypingFailure(refused);
        return;
      }
      const state = await devicesLivePlannedApi().agentState(device.id, change);
      if (state) setAgent(state);
      else setTypingFailure("Handing the device to an agent is not available on this service yet.");
    } catch (error) {
      setTypingFailure(error instanceof ApiFailure ? plain(error.message, 200) : "Something went wrong.");
    } finally {
      setAgentWorking(false);
    }
  };

  const sendText = async (enter: boolean) => {
    if (typingBusy || stopped || viewingShot || !streaming) return;
    const text = `${typed}${enter ? "\n" : ""}`;
    if (text === "") return;
    setTypingBusy(true);
    setTypingFailure("");
    try {
      const answer = await devicesLivePlannedApi().typeText(device.id, text);
      if (answer === null) setTypingFailure("This device can’t take typed text yet.");
      else setTyped("");
    } catch (error) {
      setTypingFailure(error instanceof ApiFailure ? `Couldn’t type on ${plain(device.name, 40)}. ${plain(error.message, 200)}` : "Couldn’t type on the device.");
    } finally {
      setTypingBusy(false);
    }
  };

  const actions = detail.status === "ready" && detail.data.id === device.id ? detail.data.actions : [];
  const frameAvailable = actions.includes("frame");
  const waitingForFrame = streaming || (device.state === "booted" && frameAvailable);
  const controls = controlsFor(device, actions);
  const hingeVisible = !viewingShot && !stopped && controls.hinge && hingeOpen;
  useEffect(() => {
    if (!hingeVisible) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      const live = ":not([data-closing]):not([inert])";
      if (document.querySelector(`dialog[open], [aria-modal='true'], [data-menu-root]${live}, [data-popover-root]${live}`)) return;
      const active = document.activeElement;
      const inHinge = active !== null && (hingePanelRef.current?.contains(active) ?? false);
      const onTrigger = active !== null && active === hingeTriggerRef.current;
      const lostWhileBusyInHinge = busyRef.current && startedInHingeRef.current && (active === null || active === document.body);
      if (!inHinge && !onTrigger && !lostWhileBusyInHinge) return;
      event.preventDefault();
      event.stopPropagation();
      if (hingeTriggerRef.current && !hingeTriggerRef.current.disabled) hingeTriggerRef.current.focus();
      else restoreHingeFocusRef.current = true;
      setHingeOpen(false);
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [hingeVisible]);
  useEffect(() => {
    if (hingeVisible) hingeSliderRef.current?.focus();
  }, [hingeVisible]);
  useEffect(() => {
    if (hingeVisible || busy || !restoreHingeFocusRef.current) return;
    restoreHingeFocusRef.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body) {
      hingeTriggerRef.current?.focus();
    }
  }, [hingeVisible, busy]);
  const offered = controls.buttons || controls.rotate || controls.screenshot || controls.powerOff || controls.fold || controls.hinge || controls.planned.length > 0;
  const fold = device.fold;
  const closed = fold?.posture === "closed";
  const detailOrientation = detail.status === "ready" && detail.data.id === device.id ? detail.data.orientation : undefined;
  const currentOrientation = answered.current ? device.orientation : detailOrientation ?? device.orientation;
  const orientation = orientationLabel(currentOrientation);
  const press = (name: ButtonName) => void run({ type: "button", value: name }, `press ${name} on`);
  const rotate = () => void run({ type: "rotate", value: nextOrientation(currentOrientation) }, "rotate");
  const retryLive = () => {
    if (busy) return;
    restartLive();
  };
  const tool = (label: string, icon: ReactNode, onClick: () => void, extra: { pressed?: boolean; ref?: Ref<HTMLButtonElement> } = {}) => (
    <IconButton key={label} ref={extra.ref} label={label} onClick={onClick} disabled={busy} pressed={extra.pressed}>{icon}</IconButton>
  );
  const overlay = device.state === "frozen" || device.state === "crashed" ? (
    <div className="dev-overlay" data-tone={device.state === "crashed" ? "danger" : undefined} role="alert">
      <b>{device.state === "frozen" ? "Not responding" : "The device stopped"}</b>
      <p>{device.state === "frozen" ? frozenSentence(device.unresponsive_secs) : "The device process exited."}</p>
      {device.state === "crashed" && crashedNumbers(device) ? <p className="dev-note">{crashedNumbers(device)}</p> : null}
      <NativeButton size="sm" variant={device.state === "crashed" ? "danger" : "secondary"} disabled={busy} onClick={() => (device.state === "crashed" ? void restart() : setConfirming(true))}>{restartLabel(device.state)}</NativeButton>
    </div>
  ) : null;
  const agentDriving = agent?.status === "driving";
  const agentPaused = agent?.status === "paused";
  const agentGranted = agent?.status === "granted";

  return (
    <div className="dev-view">
      <div className="dev-bar">
        <b title={plain(device.name, 60)}>{plain(device.name, 60)}</b>
        <span className="dev-meta">{stateLabel(device.state)}</span>
        {viewingShot ? <span className="dev-scope">Screenshot · View only</span>
          : live && !stopped ? <span className="dev-scope">{agentDriving ? "Live · Agent control" : "Live screen"}</span> : null}
        {orientation && device.state !== "booting" ? <span className="dev-orientation" aria-label="Orientation">{orientation}</span> : null}
        {fold ? <span className="dev-posture" aria-label="Posture">{readout(device)}</span> : null}
      </div>
      <div className="dev-stage" data-state={device.state}>
        {viewingShot ? <img className="dev-shot" src={shot.src} alt={`Screenshot of ${plain(device.name, 40)}`} /> : device.state === "booting" ? (
          <div className="dev-starting" role="status"><Loader2 size={16} strokeWidth={1.5} className="spin" aria-hidden /> Starting…</div>
        ) : device.state === "frozen" || device.state === "crashed" ? null : stopped ? (
          <div className="dev-fail" role="status">
            <span>The live screen stopped. Try again.</span>
            <NativeButton size="sm" variant="ghost" disabled={busy} onClick={retryLive}>Try again</NativeButton>
          </div>
        ) : live ? (
          <div
            className="dev-live"
            aria-label="Live screen"
            onPointerDown={(event) => {
              if (event.button !== 0) return;
              event.currentTarget.setPointerCapture?.(event.pointerId);
              const point = pointAt(event.currentTarget, event.clientX, event.clientY);
              touch.current = { pointer: event.pointerId, x: point.x, y: point.y, at: Date.now() };
              showRing(point);
            }}
            onPointerUp={(event) => {
              const held = touch.current;
              if (!held || held.pointer !== event.pointerId) return;
              touch.current = null;
              const point = pointAt(event.currentTarget, event.clientX, event.clientY);
              const distance = Math.hypot(point.x - held.x, point.y - held.y);
              if (distance <= TAP_SLOP) void sendPointer({ type: "tap", x: point.x, y: point.y });
              else void sendPointer({ type: "swipe", from: { x: held.x, y: held.y }, to: point, durationMs: Math.max(100, Date.now() - held.at) });
            }}
            onPointerCancel={() => { touch.current = null; }}
            onWheel={(event) => {
              const now = Date.now();
              if (now - wheelAt.current < 120) return;
              wheelAt.current = now;
              const point = pointAt(event.currentTarget, event.clientX, event.clientY);
              showRing(point);
              void sendPointer({ type: "scroll", x: point.x, y: point.y, deltaY: Math.sign(event.deltaY) * Math.min(1, Math.abs(event.deltaY) / 500) });
            }}
          >
            <img className="dev-shot dev-live-shot" src={live.src} alt={`Live screen of ${plain(device.name, 40)}`} draggable={false} />
            {agentDriving && live.cursor ? <span className="dev-agent-cursor" style={{ left: `${live.cursor.x * 100}%`, top: `${live.cursor.y * 100}%` }} aria-hidden /> : null}
            {ring ? <span key={ring.id} className="dev-touch-ring" style={{ left: `${ring.x * 100}%`, top: `${ring.y * 100}%` }} aria-hidden /> : null}
          </div>
        ) : (
          <p className="dev-note">{waitingForFrame ? "Starting the live screen…" : device.state === "booted" ? "No screenshot yet. Live screen is unavailable." : "Live screen is unavailable."}</p>
        )}
        {!viewingShot && !stopped && (agentDriving || agentGranted || agentPaused) ? (
          <div className="dev-agent" data-status={agent?.status} role="status">
            <span>{agentPaused ? "Paused. You are in control." : `${plain(agent?.name ?? "An agent", 40)} ${agentDriving ? "is using" : "can use"} this device`}</span>
            <NativeButton size="sm" variant="ghost" busy={agentWorking} disabled={busy} onClick={() => void setAgentHold(agentPaused ? "hand_back" : "take_over")}>
              {agentPaused ? "Hand back" : "Take over"}
            </NativeButton>
          </div>
        ) : null}
        {overlay}
      </div>
      {viewingShot ? (
        <div className="dev-live-actions">
          <NativeButton size="sm" onClick={() => setShot(null)}>Back to device</NativeButton>
        </div>
      ) : streaming && !stopped ? (
        <div className="dev-live-actions">
          <NativeButton size="sm" variant="ghost" disabled={busy || typingBusy} aria-pressed={typing} onClick={() => setTyping((open) => !open)}>Type text</NativeButton>
        </div>
      ) : null}
      {streaming && !viewingShot && !stopped && typing ? (
        <form className="dev-type" onSubmit={(event) => { event.preventDefault(); void sendText(false); }}>
          <input
            aria-label="Text to type"
            placeholder="Text to type"
            value={typed}
            maxLength={2000}
            disabled={typingBusy}
            onChange={(event) => setTyped(event.target.value)}
            onKeyDown={(event) => {
              if (event.nativeEvent.isComposing || event.key !== "Enter") return;
              event.preventDefault();
              void sendText(true);
            }}
          />
          <NativeButton size="sm" type="submit" disabled={typingBusy}>Send</NativeButton>
        </form>
      ) : null}
      {typingFailure ? <p className="field-error" role="alert">{typingFailure}</p> : null}
      {!viewingShot && stopped && controls.screenshot && device.state === "booted" ? (
        <div className="dev-rail" role="toolbar" aria-label="Device controls">
          {tool("Screenshot", <Camera size={16} strokeWidth={1.5} aria-hidden />, () => void run({ type: "screenshot" }, "take a screenshot of"))}
        </div>
      ) : viewingShot || stopped ? null : device.state === "shutdown" ? <p className="dev-note">Start this device in its own tools to use the controls.</p> : device.state === "booting" || device.state === "frozen" || device.state === "crashed" ? null : detail.status === "loading" ? <p className="dev-note" role="status">Reading what this device can do…</p> : detail.status === "error" ? detailGone ? null : (
        <div className="dev-fail" role="alert">
          <span>Could not read what this device can do.</span>
          <NativeButton size="sm" variant="ghost" disabled={busy || detail.refreshing} onClick={() => void detail.reload()}>Try again</NativeButton>
        </div>
      ) : offered ? (
        <div className="dev-rail" data-agent={agentDriving ? "driving" : undefined} role="toolbar" aria-label="Device controls">
          {controls.buttons ? <>{tool("Back", <ChevronLeft size={16} strokeWidth={1.5} aria-hidden />, () => press("back"))}{tool("Home", <House size={16} strokeWidth={1.5} aria-hidden />, () => press("home"))}{tool("Recents", <Square size={16} strokeWidth={1.5} aria-hidden />, () => press("recents"))}</> : null}
          {controls.rotate ? tool("Rotate", <RotateCw size={16} strokeWidth={1.5} aria-hidden />, rotate) : null}
          {controls.planned.map((name) => <IconButton key={name} label={`${name} (Unavailable)`} disabled>{name === "Rotate" ? <RotateCw size={16} strokeWidth={1.5} aria-hidden /> : <House size={16} strokeWidth={1.5} aria-hidden />}</IconButton>)}
          {controls.screenshot ? tool("Screenshot", <Camera size={16} strokeWidth={1.5} aria-hidden />, () => void run({ type: "screenshot" }, "take a screenshot of")) : null}
          {controls.powerOff ? tool("Power off", <Power size={16} strokeWidth={1.5} aria-hidden />, () => void run({ type: "power_off" }, "power off")) : null}
          {controls.fold ? <span className="dev-sep" aria-hidden /> : null}
          {controls.fold && fold?.posture !== "closed" ? tool("Fold", <FoldHorizontal size={16} strokeWidth={1.5} aria-hidden />, () => void run({ type: "fold" }, "fold")) : null}
          {controls.fold && (closed || fold?.posture == null) ? tool("Unfold", <UnfoldHorizontal size={16} strokeWidth={1.5} aria-hidden />, () => void run({ type: "unfold" }, "unfold")) : null}
          {controls.hinge ? tool("Hinge angle", <SlidersHorizontal size={16} strokeWidth={1.5} aria-hidden />, () => setHingeOpen((open) => !open), { pressed: hingeOpen, ref: hingeTriggerRef }) : null}
        </div>
      ) : null}
      {hingeVisible ? (
        <div
          ref={hingePanelRef}
          className="dev-hinge"
          role="dialog"
          aria-label="Hinge angle"
          onKeyDown={(event) => {
            if (event.key !== "Escape" || event.defaultPrevented || event.nativeEvent.isComposing) return;
            event.preventDefault();
            event.stopPropagation();
            const active = document.activeElement;
            if (active === null || active === document.body || (hingePanelRef.current?.contains(active) ?? false)) {
              if (hingeTriggerRef.current && !hingeTriggerRef.current.disabled) hingeTriggerRef.current.focus();
              else restoreHingeFocusRef.current = true;
            }
            setHingeOpen(false);
          }}
        >
          <div className="dev-hinge-head"><b>Hinge angle</b><span>{draft}°</span></div>
          <input ref={hingeSliderRef} type="range" aria-label="Angle in degrees" min={HINGE_MIN} max={HINGE_MAX} step={1} value={draft} disabled={busy} onChange={(event) => setDraft(clampAngle(Number(event.target.value)))} />
          <div className="dev-hinge-ends"><span>{HINGE_MIN}°</span><span>{HINGE_MAX}°</span></div>
          <div className="dev-presets">
            <NativeButton size="sm" disabled={busy} onClick={() => void run({ type: "hinge", angle: draft }, "set the hinge of")}>Set angle</NativeButton>
            {PRESETS.map(({ preset, label }) => <NativeButton key={preset} size="sm" variant="ghost" disabled={busy} onClick={() => void run({ type: "hinge_preset", preset }, "set the hinge of")}>{label}</NativeButton>)}
          </div>
        </div>
      ) : null}
      {busy ? <p className="dev-note" role="status">Working on {plain(device.name, 40)}…</p> : null}
      {failure ? (
        <div className="dev-fail" role="alert"><span>{failure.text}</span><NativeButton size="sm" variant="ghost" disabled={busy} onClick={failure.again}>Try again</NativeButton></div>
      ) : null}
      {!viewingShot && <p className="dev-planned"><DeviceToolsButton device={device} /></p>}
      {confirming ? (
        <Dialog
          title="Restart this device?"
          onClose={() => setConfirming(false)}
          footer={<>
            <NativeButton onClick={() => setConfirming(false)} data-dialog-focus>Not now</NativeButton>
            <NativeButton variant="primary" onClick={() => { setConfirming(false); void restart(); }}>Restart device</NativeButton>
          </>}
        >
          <p className="tw-name">{plain(device.name, 40)}</p>
          <p>It is stopped and started again. Anything open on it is lost.</p>
        </Dialog>
      ) : null}
    </div>
  );
}
