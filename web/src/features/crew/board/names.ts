/** Frame ids of Crew Designs (Pass 508, reviewer picker). Each opens at `#/preview/crew/<id>`. */
export const BOARD_FRAMES = [
  "acp-status-crew-reviewer-picker",
  "acp-status-crew-reviewer-picker-narrow",
] as const;

export type BoardFrameId = (typeof BOARD_FRAMES)[number];
