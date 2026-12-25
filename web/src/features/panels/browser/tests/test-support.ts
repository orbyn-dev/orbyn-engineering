import type { PreviewTab } from "../../../../api/types";

export class FakePreviewSocket {
  static last: FakePreviewSocket | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor() {
    FakePreviewSocket.last = this;
  }
  close() {}
}

export function makePreviewTab(patch: Partial<PreviewTab> = {}): PreviewTab {
  return {
    id: "p",
    thread_id: "t",
    url: "https://example.com/",
    title: "Example",
    control: "human",
    recording: false,
    viewers: 1,
    width: 1280,
    height: 800,
    can_go_back: false,
    can_go_forward: false,
    zoom: 1,
    appearance: "system",
    mobile: false,
    private: false,
    profile: null,
    opened_by: "person",
    crashed: false,
    load: "idle",
    ...patch,
  };
}
