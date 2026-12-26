import { vi } from "vitest";

export type FakeSpeechRec = {
  continuous: boolean;
  interimResults: boolean;
  onresult: ((e: { results: Array<{ 0: { transcript: string } }> }) => void) | null;
  onerror: ((e: { error?: string; message?: string }) => void) | null;
  onend: (() => void) | null;
  start: ReturnType<typeof vi.fn>;
  stop: ReturnType<typeof vi.fn>;
  abort: ReturnType<typeof vi.fn>;
};

export function installFakeSpeechRec(options?: { delayed?: boolean; throwOnStart?: () => Error | null }): FakeSpeechRec[] {
  const recs: FakeSpeechRec[] = [];
  class MockSpeechRecognition {
    continuous = false;
    interimResults = false;
    onresult: FakeSpeechRec["onresult"] = null;
    onerror: FakeSpeechRec["onerror"] = null;
    onend: FakeSpeechRec["onend"] = null;
    start = vi.fn(() => {
      const err = options?.throwOnStart?.();
      if (err) throw err;
    });
    stop = vi.fn(() => { if (!options?.delayed) this.onend?.(); });
    abort = vi.fn();
    constructor() {
      recs.push(this as unknown as FakeSpeechRec);
    }
  }
  (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition = MockSpeechRecognition;
  return recs;
}
