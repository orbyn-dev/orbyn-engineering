export type SseFrame = {
  eventName: string | undefined;
  data: string;
};

/** Incremental `text/event-stream` parser preserving `event:` names and `data:` payloads. */
export class SseFrameParser {
  private buffer = "";
  private currentEvent: string | undefined;
  private dataLines: string[] = [];

  push(chunk: string): SseFrame[] {
    this.buffer += chunk;
    const out: SseFrame[] = [];
    for (;;) {
      const match = /\r\n|\n|\r/.exec(this.buffer);
      if (!match) break;
      // A lone trailing CR might be the first half of CRLF in the next chunk.
      if (match[0] === "\r" && match.index === this.buffer.length - 1) break;
      const line = this.buffer.slice(0, match.index);
      this.buffer = this.buffer.slice(match.index + match[0].length);
      if (line === "") {
        if (this.dataLines.length > 0) {
          out.push({
            eventName: this.currentEvent,
            data: this.dataLines.join("\n"),
          });
        }
        this.currentEvent = undefined;
        this.dataLines = [];
      } else if (line.startsWith(":")) {
        continue;
      } else if (line.startsWith("event:")) {
        this.currentEvent = line.slice(6).trim();
      } else if (line.startsWith("data:")) {
        const value = line.slice(5);
        this.dataLines.push(value.startsWith(" ") ? value.slice(1) : value);
      }
    }
    return out;
  }
}

/** Incremental `text/event-stream` parser. Only `data:` carries information here. */
export class SseParser {
  private readonly frames = new SseFrameParser();

  push(chunk: string): string[] {
    return this.frames.push(chunk).map((frame) => frame.data);
  }
}
