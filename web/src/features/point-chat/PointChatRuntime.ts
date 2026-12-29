import { useEffect } from "react";
import { bridge, invokeBridge, listenBridgeEvent } from "../../api/bridge";
import { isRecord } from "../../lib/storage";
import { useConnection } from "../../product/state/connection";
import { useUi } from "../../product/state/ui";
import { transferSnapshots, useSnapshot } from "../snapshot";
import { pointChatChannel } from "./channel";
import type { Destination, Receipt } from "./delivery";
import { receiptStatus, type PointChatAction } from "./model";
import { createSession } from "./session/session";

function reveal() {
  void invokeBridge("menubar_action", { action: { type: "open_orbyn" } });
}

function appearance() {
  const { theme, preset, reduceMotion } = document.documentElement.dataset;
  return { theme: theme === "dark" ? (preset === "dim" ? "dim" as const : "dark" as const) : "light" as const,
    reducedMotion: reduceMotion === "true" };
}

// Only the main window owns this runtime. The panel can act on the currently
// displayed list by index but cannot nominate a workspace, thread or file.
export function mountPointChat() {
  let active: ReturnType<typeof createSession<Destination, Receipt>> | undefined;
  let loading = false;
  let disposed = false;
  let generation = 0;
  let handoff: number | undefined;
  function deliveryInterrupted(confirmed: boolean) {
    if (disposed) return;
    reveal();
    useUi.getState().pushToast(confirmed
      ? "The panel closed. Check the conversation for the latest update."
      : "Delivery unconfirmed. Check the conversation before sending again.", confirmed ? "needs" : "failed");
  }
  function unavailable(transfer?: () => Promise<void>, destination?: string) {
    if (disposed) return;
    reveal();
    const ui = useUi.getState();
    if (!transfer) {
      ui.pushToast("Point and Chat couldn’t open. Choose the area again.", "failed",
        { label: "Retake", run: () => { void open(); } });
      return;
    }
    handoff = ui.pushToast(`The panel couldn’t open. Add only the selection to the draft in ${destination}?`,
      "failed", { label: "Add to draft", run: () => { void transfer(); } }, { durationMs: 60_000 });
  }
  async function open() {
    if (loading || disposed) return;
    if (active && !active.fallbackPending()) return active.show();
    loading = true;
    const request = generation;
    try {
      if (active) await active.finish();
      const delivery = await import("./delivery");
      if (disposed || generation !== request) return;
      const session = crypto.randomUUID();
      const channel = pointChatChannel((frame) => {
        if (!isRecord(frame) || frame.session !== session || !isRecord(frame.action) ||
          typeof frame.action.kind !== "string" || active !== owner) return;
        // The shell already decoded the tagged action and checked its caller.
        void owner.act(frame.action as PointChatAction);
      });
      if (!channel) return unavailable();
      const owner = createSession<Destination, Receipt>({
        destinations: delivery.listDestinations,
        pick: () => useSnapshot.getState().pickForPointChat(),
        async panel(operation) {
          const native = bridge();
          if (!native?.invoke) throw new Error("Desktop unavailable");
          await native.invoke("point_chat_panel", { session, operation,
            actions: operation.kind === "show" ? channel.id : null });
        },
        prepare: delivery.createDelivery,
        receiptStatus, watch: delivery.watchDelivery,
        open: delivery.openDelivery,
        async draft(destination, shots, prompt, current) {
          if (!destination.threadId || !current()) throw new Error("Destination changed");
          const recipient = await delivery.openDestination(destination, current);
          await transferSnapshots(recipient.threadId, shots.map((shot) => ({ ...shot, recipient })), prompt, current);
        },
        textAllowed: () => useUi.getState().snapshotIncludeAccessibility,
        appearance, reveal, unavailable, deliveryInterrupted,
        setup: () => useSnapshot.getState().openSetup(),
        ended() {
          channel.dispose();
          if (active === owner) {
            active = undefined;
            if (handoff !== undefined) useUi.getState().dismissToast(handoff);
            handoff = undefined;
          }
        },
      });
      active = owner;
      await owner.start();
    } catch {
      if (!disposed && generation === request) unavailable();
      void active?.finish(true);
    } finally {
      loading = false;
    }
  }
  const expire = () => {
    generation++;
    active?.expire();
  };
  const close = () => {
    generation++;
    void active?.finish();
  };
  const unregister = useSnapshot.getState().registerPointChat(() => { void open(); });
  const stopLock = listenBridgeEvent("snapshot://locked", expire);
  const stopService = useConnection.subscribe((state, prior) => {
    if ((state.restarting && !prior.restarting) || (state.serviceDown && !prior.serviceDown)) expire();
  });
  const stopPreferences = useUi.subscribe((state, prior) => {
    if (!state.snapshotEnabled && prior.snapshotEnabled) close();
    else if (!state.snapshotIncludeAccessibility && prior.snapshotIncludeAccessibility) {
      void active?.act({ kind: "text", enabled: false });
    }
  });
  window.addEventListener("pagehide", close);
  return () => {
    disposed = true;
    unregister();
    stopPreferences();
    stopService();
    stopLock();
    window.removeEventListener("pagehide", close);
    close();
  };
}

export function PointChatRuntime() {
  useEffect(mountPointChat, []);
  return null;
}
