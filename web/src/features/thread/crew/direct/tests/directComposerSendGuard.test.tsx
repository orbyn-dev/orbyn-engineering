import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DirectBotMessage } from "../../../../../generated/DirectBotMessage";
import { clearDirectStoreForTest } from "../directStore";
import { DirectComposer } from "../DirectComposer";
import {
  directMessageFor as messageFor,
  directTextbox as textbox,
  installDirectComposerFetch,
  json,
  renderDirectComposer as setup,
  type DirectPostBody,
  type DirectPostRecord,
} from "../../support/directComposerHarness";

let posts: DirectPostRecord[];
let serverMessages: DirectBotMessage[];
let postHandler: (body: DirectPostBody, botId: string) => Promise<Response> | Response;

beforeEach(() => {
  posts = [];
  serverMessages = [];
  postHandler = (body, botId) => json({ message: messageFor(body, "queued", botId), replayed: false, delegated_bots: [] });
  installDirectComposerFetch({
    getMessages: (botId) => serverMessages.filter((entry) => entry.bot_id === botId),
    onPost: (body, botId) => {
      posts.push({ botId, body });
      return postHandler(body, botId);
    },
    onStored: (stored) => {
      serverMessages = [...serverMessages.filter((entry) => entry.client_message_id !== stored.client_message_id), stored];
    },
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  clearDirectStoreForTest();
});

describe("DirectComposer send guard and scope isolation", () => {
  it("sends only one request on rapid double-click before React re-renders", async () => {
    let resolvePost!: (response: Response) => void;
    postHandler = () => new Promise<Response>((resolve) => {
      resolvePost = resolve;
    });
    const { user } = setup();
    await user.type(textbox(), "send once");
    const sendButton = screen.getByRole("button", { name: "Send to U2" });
    act(() => {
      fireEvent.click(sendButton);
      fireEvent.click(sendButton);
    });
    await waitFor(() => expect(posts).toHaveLength(1));
    await act(async () => {
      resolvePost(json({ message: messageFor(posts[0]!.body, "queued", "U2"), replayed: false, delegated_bots: [] }));
    });
    await waitFor(() => expect(textbox().value).toBe(""));
    expect(posts).toHaveLength(1);
  });

  it("sends only one request on rapid double-Enter before React re-renders", async () => {
    let resolvePost!: (response: Response) => void;
    postHandler = () => new Promise<Response>((resolve) => {
      resolvePost = resolve;
    });
    const { user } = setup();
    await user.type(textbox(), "enter once");
    const field = textbox();
    act(() => {
      fireEvent.keyDown(field, { key: "Enter" });
      fireEvent.keyDown(field, { key: "Enter" });
    });
    await waitFor(() => expect(posts).toHaveLength(1));
    await act(async () => {
      resolvePost(json({ message: messageFor(posts[0]!.body, "queued", "U2"), replayed: false, delegated_bots: [] }));
    });
    await waitFor(() => expect(textbox().value).toBe(""));
    expect(posts).toHaveLength(1);
  });

  it("does not leak a late notice or clear sending state when switching bots mid-send", async () => {
    const resolvers: Record<string, (response: Response) => void> = {};
    postHandler = (_body, botId) => new Promise<Response>((resolve) => {
      resolvers[botId] = resolve;
    });
    const { user, rerender, onSent, onRefreshBots } = setup();
    await user.type(textbox(), "for U2");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(posts).toHaveLength(1));
    expect(posts[0]!.botId).toBe("U2");

    rerender(
      <DirectComposer
        threadId="lead"
        projectId="p1"
        botId="U3"
        botName="U3"
        botState="dormant"
        hasSession={false}
        workerThreadId={null}
        attemptId={null}
        onRefreshBots={onRefreshBots}
        onSent={onSent}
      />,
    );

    await user.type(textbox(), "for U3");
    const sendU3 = screen.getByRole("button", { name: "Send to U3" });
    expect(sendU3).toBeEnabled();
    await user.click(sendU3);
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(posts[1]!.botId).toBe("U3");
    expect(screen.getByRole("button", { name: "Send to U3" })).toBeDisabled();

    // Bot A (U2) resolves late while Bot B (U3) is still sending.
    await act(async () => {
      resolvers.U2!(json({ message: messageFor(posts[0]!.body, "queued", "U2"), replayed: false, delegated_bots: [] }));
    });

    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("button", { name: "Send to U3" })).toBeDisabled();
    expect(onSent).not.toHaveBeenCalled();
    expect(onRefreshBots).not.toHaveBeenCalled();

    // Bot B (U3) now resolves cleanly.
    await act(async () => {
      resolvers.U3!(json({ message: messageFor(posts[1]!.body, "queued", "U3"), replayed: false, delegated_bots: [] }));
    });

    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Queued for U3 · waiting for the bot slot."));
    await waitFor(() => expect(textbox().value).toBe(""));
    expect(onSent).toHaveBeenCalledTimes(1);
    expect(onSent).toHaveBeenCalledWith("for U3");
  });

  it("does not clear Bot B sending state when Bot A fails late after switching bots", async () => {
    let rejectU2!: (error: unknown) => void;
    let resolveU3!: (response: Response) => void;
    postHandler = (_body, botId) => new Promise<Response>((resolve, reject) => {
      if (botId === "U2") rejectU2 = reject;
      else resolveU3 = resolve;
    });
    const { user, rerender } = setup();
    await user.type(textbox(), "fail on U2");
    await user.click(screen.getByRole("button", { name: "Send to U2" }));
    await waitFor(() => expect(posts).toHaveLength(1));

    rerender(
      <DirectComposer
        threadId="lead"
        projectId="p1"
        botId="U3"
        botName="U3"
        botState="dormant"
        hasSession={false}
        workerThreadId={null}
        attemptId={null}
      />,
    );

    await user.type(textbox(), "still sending on U3");
    await user.click(screen.getByRole("button", { name: "Send to U3" }));
    await waitFor(() => expect(posts).toHaveLength(2));
    expect(screen.getByRole("button", { name: "Send to U3" })).toBeDisabled();

    await act(async () => {
      rejectU2(new TypeError("Failed to fetch"));
    });

    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("button", { name: "Send to U3" })).toBeDisabled();

    await act(async () => {
      resolveU3(json({ message: messageFor(posts[1]!.body, "queued", "U3"), replayed: false, delegated_bots: [] }));
    });
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Queued for U3 · waiting for the bot slot."));
  });
});
