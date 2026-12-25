import { highlight } from "./highlightEngine";

self.onmessage = ({ data }: MessageEvent<{ id: number; code: string; lang: string }>) => {
  const { code, lang, id } = data;
  void highlight(code, lang).then(
    (lines) => self.postMessage({ id, lines }),
    () => self.postMessage({ id, lines: null }),
  );
};
