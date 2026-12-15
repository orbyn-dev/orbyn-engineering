import { useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import { ContextMenu } from "../../../ui/native";
import type { FileHandoff } from "./useFileHandoff";

export function useExplorerMenu(files?: FileHandoff) {
  const anchor = useRef<HTMLElement | null>(null);
  const [menu, setMenu] = useState<{ path: string; x: number; y: number; target?: string }>();
  const disabled = !menu?.target || files?.target !== menu.target;
  const invoke = (action: "attach" | "outside") => {
    if (menu && !disabled && anchor.current?.isConnected) files?.[action](menu.path);
  };
  function fileMenu(path: string) {
    if (!files) return {};
    function open(event: MouseEvent | KeyboardEvent) {
      event.preventDefault();
      anchor.current = event.currentTarget as HTMLElement;
      const rect = anchor.current.getBoundingClientRect();
      const mouse = "clientX" in event && (event.clientX || event.clientY) ? event : null;
      setMenu({ path, target: files?.target, x: mouse?.clientX ?? rect.left, y: mouse?.clientY ?? rect.bottom });
    }
    return {
      onContextMenu: open,
      onKeyDown(event: KeyboardEvent) {
        if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) open(event);
      },
    };
  }
  return {
    fileMenu,
    popup: menu && <ContextMenu open anchorRef={anchor} position={menu} ariaLabel="File" onClose={() => setMenu(undefined)}
      sections={[{ label: disabled ? "Open a Chat in this checkout first" : undefined, items: [
        { id: "outside", label: "Open in an outside editor", disabled, onSelect: () => invoke("outside") },
        { id: "attach", label: "Add to Chat", disabled, onSelect: () => invoke("attach") },
      ] }]} />,
  };
}
