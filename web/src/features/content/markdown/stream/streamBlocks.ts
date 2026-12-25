import { parseBlocks, type Block } from "../../../../lib/markdown";

/** Keep one committed prefix per mounted message. Only append-only changes
 * can reuse it. HTML and display math can close across paragraph boundaries,
 * so leave those constructs and everything after them to the full parser. */
export function createBlockParser() {
  let previous = "";
  let offset = 0;
  let prefix: Block[] = [];
  return (text: string, minLength = 2048): Block[] => {
    const eligible = text.length >= minLength && text.length <= 512 * 1024 && !text.includes("\r");
    if (!eligible || !text.startsWith(previous)) {
      previous = "";
      offset = 0;
      prefix = [];
    }
    if (!eligible) return parseBlocks(text.split(/\r\n|\n|\r/));

    const tail = text.slice(offset);
    const lines = tail.split("\n");
    const unsafe = lines.findIndex((line) => line.includes("<") || line.trimStart().startsWith("$$"));
    let nextLine = 0;
    let count = 0;
    const blocks = parseBlocks(lines, 0, (line, length) => {
      if (unsafe < 0 || line <= unsafe) {
        nextLine = line;
        count = length;
      }
    });
    const result = prefix.length ? prefix.concat(blocks) : blocks;
    if (nextLine) {
      for (let i = 0; i < nextLine; i++) offset += lines[i]!.length + 1;
      prefix = result.slice(0, prefix.length + count);
    }
    previous = text;
    return result;
  };
}
