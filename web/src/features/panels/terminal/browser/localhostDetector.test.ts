import { describe, expect, it } from "vitest";
import { detectLoopbackServerUrls, loopbackLabel } from "./localhostDetector";

describe("detectLoopbackServerUrls", () => {
  it("detects localhost, 127.0.0.1, and [::1] URLs across http and https", () => {
    const output = [
      "  ➜  Local:   \x1b[36mhttp://localhost:5173/\x1b[0m",
      "API listening at https://127.0.0.1:8443/api/health.",
      "IPv6 preview ready: http://[::1]:3000/app?tab=1)",
    ].join("\n");

    expect(detectLoopbackServerUrls(output)).toEqual([
      "http://localhost:5173/",
      "https://127.0.0.1:8443/api/health",
      "http://[::1]:3000/app?tab=1",
    ]);
  });

  it("ignores invalid ports (0, leading zero, > 65535) and non-loopback hosts", () => {
    const output = [
      "http://localhost:0/",
      "http://localhost:08080/",
      "http://127.0.0.1:65536/bad",
      "http://[::1]:99999/",
      "http://localhost/",
      "http://localhost.evil.com:3000/",
      "https://example.com:8080/",
      "http://user:pass@localhost:3000/",
      "https://evil.com/?next=http://localhost:3000/",
      "http://localhost:65535/ok",
    ].join("\n");

    expect(detectLoopbackServerUrls(output)).toEqual(["http://localhost:65535/ok"]);
  });

  it("deduplicates repeated URLs while preserving order", () => {
    const output = "Server: http://localhost:4000\nReady: http://localhost:4000\nAlt: http://127.0.0.1:4001";
    expect(detectLoopbackServerUrls(output)).toEqual([
      "http://localhost:4000",
      "http://127.0.0.1:4001",
    ]);
  });

  it("formats compact host labels", () => {
    expect(loopbackLabel("http://localhost:5173/dashboard")).toBe("localhost:5173");
    expect(loopbackLabel("http://[::1]:3000/")).toBe("[::1]:3000");
  });
});
