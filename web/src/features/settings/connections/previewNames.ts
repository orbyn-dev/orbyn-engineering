export const CONNECTION_PREVIEW_FRAMES = ["conn-defs", "conn-compare"] as const;
export type ConnectionPreviewFrame = (typeof CONNECTION_PREVIEW_FRAMES)[number];
