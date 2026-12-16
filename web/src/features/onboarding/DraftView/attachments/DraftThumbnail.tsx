import { useLayoutEffect, useRef } from "react";

export function DraftThumbnail({ file }: { file: File }) {
  const image = useRef<HTMLImageElement>(null);
  useLayoutEffect(() => {
    if (!image.current) return;
    const url = URL.createObjectURL(file);
    image.current.src = url;
    return () => URL.revokeObjectURL(url);
  }, [file]);
  return <img ref={image} alt="" className="attachment-thumb" width={28} height={28} />;
}
