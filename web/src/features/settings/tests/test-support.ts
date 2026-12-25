import { readFileSync } from "node:fs";
import { join } from "node:path";

const tokens = readFileSync(join(process.cwd(), "src", "styles/tokens.css"), "utf8");

/** A px token from styles/tokens.css. */
export function tokenPx(name: string): number {
  const found = new RegExp(`--${name}:\\s*(\\d+(?:\\.\\d+)?)px`).exec(tokens)?.[1];
  if (found === undefined) throw new Error(`--${name} is not a pixel token`);
  return Number(found);
}
