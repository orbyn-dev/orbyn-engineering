const utf8 = new TextEncoder();

/** Count UTF-8 bytes with bounded scratch storage. */
export function utf8Size(text: string): number {
  const buffer = new Uint8Array(Math.min(text.length * 3, 128 * 1024));
  let bytes = 0;
  let offset = 0;
  while (offset < text.length) {
    const { read, written } = utf8.encodeInto(text.slice(offset), buffer);
    bytes += written;
    offset += read;
  }
  return bytes;
}

/** encodeInto leaves a whole code point out if its encoding would cross the boundary. */
export function utf8Prefix(text: string, limit: number): string {
  const { read } = utf8.encodeInto(text, new Uint8Array(Math.min(limit, text.length * 3)));
  return text.slice(0, read);
}
