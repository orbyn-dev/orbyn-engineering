import { act } from "@testing-library/react";
import { vi } from "vitest";

/** The system notification a hook makes: the title, the options and the click it installs. */
export class SentNotification {
  static permission: NotificationPermission = "granted";
  static sent: SentNotification[] = [];
  onclick: (() => void) | null = null;
  readonly close = vi.fn();
  constructor(readonly title: string, readonly options?: { body?: string; tag?: string }) {
    SentNotification.sent.push(this);
  }
}

/** Settles reads and state updates a timer callback starts. */
export const flush = () =>
  act(async () => {
    for (let step = 0; step < 10; step += 1) await Promise.resolve();
  });

/** Advances fake time and lets the requests it starts finish. */
export const advance = async (ms: number) => {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
  await flush();
};
