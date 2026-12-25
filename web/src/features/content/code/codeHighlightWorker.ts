import { highlightLocal, type Token } from "./codeHighlightCore";

export interface HighlightRequest {
  id: number;
  code: string;
  lang: string;
}

export interface HighlightResponse {
  id: number;
  lines: Token[][] | null;
  failed?: boolean;
}

self.onmessage = (event: MessageEvent<HighlightRequest>) => {
  const { id, code, lang } = event.data;
  void highlightLocal(code, lang).then(
    (lines) => self.postMessage({ id, lines } satisfies HighlightResponse),
    () => self.postMessage({ id, lines: null, failed: true } satisfies HighlightResponse),
  );
};
