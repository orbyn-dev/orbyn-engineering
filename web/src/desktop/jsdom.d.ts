// jsdom ships no types and @types/jsdom is not a dependency; this covers only what the loader page test uses.
declare module "jsdom" {
  export class JSDOM {
    constructor(
      html: string,
      options?: { runScripts?: "dangerously" | "outside-only"; url?: string; beforeParse?: (window: Window & typeof globalThis) => void },
    );
    readonly window: Window & typeof globalThis;
  }
}
