/** The image types a browser can draw; HEIC, HEIF and TIFF stay filename-only. */
const UNDRAWABLE = new Set(["image/heic", "image/heif", "image/tiff"]);

export const canDrawImageThumbnail = (file: File) =>
  file.type.startsWith("image/") && !UNDRAWABLE.has(file.type.toLowerCase());
