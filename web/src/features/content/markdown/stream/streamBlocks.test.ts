// @vitest-environment node
import { expect, it } from "vitest";
import { parseBlocks } from "../../../../lib/markdown";
import { createBlockParser } from "./streamBlocks";

it("reuses completed blocks and matches a full parse at each stream boundary", () => {
  const parse = createBlockParser();
  let text = "Complete paragraph with **markup**. ".repeat(70) + "\n\nStart";
  const first = parse(text)[0];
  for (const chunk of [
    "\n\n- item\n\n", "  continuation\n\n", "plain\n\n\u0060\u0060", "\u0060ts\nconst x = 1;\n\n",
    "inside\n\u0060\u0060\u0060\n\n", "a | b\n", "- | -\n1 | 2", "\n\n$$\nmath\n\nnot final", "\n$$",
    "\n\n<details>\n\n", "content\n\n</details>", "\n\ntrailing\r", "\nlast",
  ]) {
    text += chunk;
    const result = parse(text);
    expect(result).toEqual(parseBlocks(text.split(/\r\n|\n|\r/)));
    if (!text.includes("\r")) expect(result[0]).toBe(first);
  }
  const edited = text.replace("Complete", "Corrected").replaceAll("\r", "");
  expect(parse(edited)).toEqual(parseBlocks(edited.split("\n")));
  expect(parse("rewound")).toEqual(parseBlocks(["rewound"]));
});
