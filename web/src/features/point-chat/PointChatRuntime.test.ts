import { afterEach, expect, it, vi } from "vitest";
import { useUi } from "../../product/state/ui";
import { mountPointChat } from "./PointChatRuntime";

const shell = vi.hoisted(() => ({
  invoke: vi.fn(), reveal: vi.fn(), transfer: vi.fn(), openDestination: vi.fn(),
  register: vi.fn(), receive: vi.fn(), send: vi.fn(), dispose: vi.fn(),
}));
vi.mock("../../api/bridge", async (load) => ({
  ...await load<typeof import("../../api/bridge")>(),
  bridge: () => ({ invoke: shell.invoke }), invokeBridge: shell.reveal, listenBridgeEvent: () => () => {},
}));
vi.mock("./channel", () => ({
  pointChatChannel(receive: (message: unknown) => void) {
    shell.receive.mockImplementation(receive);
    return { id: "channel", dispose: shell.dispose };
  },
}));
vi.mock("../snapshot", () => ({
  useSnapshot: { getState: () => ({
    registerPointChat: shell.register,
    pickForPointChat: async () => ({
      name: "one", captureId: "one", preview: "blob:one", file: new File(["one"], "one"),
      source: { app_name: "App", window_title: "Private" },
    }),
  }) },
  transferSnapshots: shell.transfer, withoutAccessibleText: (source: unknown) => source,
}));
vi.mock("./delivery", () => ({
  listDestinations: async () => [{
    id: "a", threadId: "t", kind: "solo", preferred: true, label: "Invoices › Export · Solo", notice: "Local",
  }],
  openDestination: shell.openDestination, openDelivery: vi.fn(), watchDelivery: vi.fn(),
  createDelivery: () => ({ send: shell.send, uncertain: true }),
}));

let unmount: () => void;
function start() {
  vi.stubGlobal("URL", class extends URL { static override revokeObjectURL = vi.fn(); });
  shell.openDestination.mockResolvedValue({ threadId: "t", mode: "solo" });
  shell.register.mockReturnValue(() => {});
  unmount = mountPointChat();
  shell.register.mock.calls[0]![0]();
}
afterEach(() => {
  unmount();
  for (const toast of useUi.getState().toasts) useUi.getState().dismissToast(toast.id);
  vi.unstubAllGlobals();
  vi.resetAllMocks();
});

it("names the pinned conversation and requires an explicit selection-only draft action", async () => {
  shell.invoke.mockRejectedValueOnce(new Error("show failed"));
  start();
  await vi.waitFor(() => expect(useUi.getState().toasts).toHaveLength(1));
  const toast = useUi.getState().toasts[0]!;
  expect(toast.text).toContain("Invoices › Export · Solo");
  expect(toast.text).toContain("only the selection");
  expect(toast.action?.label).toBe("Add to draft");
  expect(shell.transfer).not.toHaveBeenCalled();
  expect(shell.openDestination).not.toHaveBeenCalled();
  toast.action!.run();
  await vi.waitFor(() => expect(shell.transfer).toHaveBeenCalledExactlyOnceWith("t",
    [expect.objectContaining({ captureId: "one", recipient: { threadId: "t", mode: "solo" } })], "", expect.any(Function)));
  expect(useUi.getState().toasts).toHaveLength(0);
  expect(shell.send).not.toHaveBeenCalled();
});

it("warns about a lost acknowledgement without offering a new send or a retake", async () => {
  shell.send.mockRejectedValueOnce(new Error("lost"));
  start();
  await vi.waitFor(() => expect(shell.invoke).toHaveBeenCalled());
  const { session } = shell.invoke.mock.calls[0]![1];
  shell.receive({ session, action: { kind: "ready" } });
  shell.invoke.mockImplementation(async (_, { operation }) => {
    if (operation.view?.phase === "retry") throw new Error("update failed");
  });
  shell.receive({ session, action: { kind: "send", prompt: "Compare" } });
  await vi.waitFor(() => expect(useUi.getState().toasts).toHaveLength(1));
  const toast = useUi.getState().toasts[0]!;
  expect(toast.text).toMatch(/Delivery unconfirmed/);
  expect(toast.action).toBeUndefined();
  expect(shell.send).toHaveBeenCalledOnce();
  expect(shell.transfer).not.toHaveBeenCalled();
  expect(shell.dispose).toHaveBeenCalledOnce();
});

it("dismisses a stale handoff when a new picker replaces the failed panel", async () => {
  shell.invoke.mockRejectedValueOnce(new Error("show failed"));
  start();
  await vi.waitFor(() => expect(useUi.getState().toasts).toHaveLength(1));
  const previous = useUi.getState().toasts[0]!.action!;
  shell.register.mock.calls[0]![0]();
  await vi.waitFor(() => expect(useUi.getState().toasts).toHaveLength(0));
  previous.run();
  expect(shell.openDestination).not.toHaveBeenCalled();
  expect(shell.transfer).not.toHaveBeenCalled();
  expect(shell.dispose).toHaveBeenCalledOnce();
});
