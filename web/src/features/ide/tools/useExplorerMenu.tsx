import { revealLabel } from "../revealLabel";
import { useRef, useState, type KeyboardEvent, type MouseEvent } from "react";
import { canSendPersonKey } from "../../../api/personKey";
import { ContextMenu, type ContextMenuSection } from "../../../ui/native";
import { copyTextToClipboard, joinCheckoutPath } from "../editor/editorMenu";
import type { CodeSession } from "../session/codeSession";
import { openInOutsideEditor, revealInFinder } from "../workbench/tabUtils";
import type { FileHandoff } from "./useFileHandoff";

export interface ExplorerMenuActions {
  onNewFile(folder: string): void;
  onNewFolder(folder: string): void;
  onRename(path: string, directory: boolean): void;
  onDelete(path: string, directory: boolean): void;
}

interface MenuTarget {
  path: string;
  directory: boolean;
  readOnly: boolean;
  x: number;
  y: number;
  chatTarget?: string;
}

export function useExplorerMenu(
  session: CodeSession,
  locked: boolean,
  busy: boolean,
  actions: ExplorerMenuActions,
  files?: FileHandoff,
  cwd?: string,
) {
  const anchor = useRef<HTMLElement | null>(null);
  const [menu, setMenu] = useState<MenuTarget>();

  function openMenu(event: MouseEvent | KeyboardEvent, path: string, directory: boolean, readOnly: boolean) {
    event.preventDefault();
    event.stopPropagation();
    anchor.current = event.currentTarget as HTMLElement;
    const rect = anchor.current.getBoundingClientRect();
    const mouse = "clientX" in event && (event.clientX || event.clientY) ? event : null;
    setMenu({
      path,
      directory,
      readOnly,
      chatTarget: files?.target,
      x: mouse?.clientX ?? rect.left,
      y: mouse?.clientY ?? rect.bottom,
    });
  }

  function entryMenu(path: string, directory: boolean, readOnly = false) {
    return {
      onContextMenu(event: MouseEvent) {
        openMenu(event, path, directory, readOnly);
      },
      onKeyDown(event: KeyboardEvent) {
        if (event.key === "ContextMenu" || (event.shiftKey && event.key === "F10")) {
          openMenu(event, path, directory, readOnly);
        }
      },
    };
  }

  function buildSections(target: MenuTarget): ContextMenuSection[] {
    const canMutate = !locked && !busy && !target.readOnly && canSendPersonKey();
    const canOpenOutside = canSendPersonKey() && (typeof session.api.openOutside === "function" || Boolean(files?.target));
    const canReveal = canSendPersonKey() && typeof session.api.openOutside === "function";
    const chatEnabled = Boolean(target.chatTarget && files?.target === target.chatTarget && anchor.current?.isConnected);
    const parentFolder = target.directory
      ? target.path
      : target.path.split("/").slice(0, -1).join("/");

    const sections: ContextMenuSection[] = [
      {
        id: "create",
        items: [
          { id: "new-file", label: "New File", disabled: !canMutate, onSelect: () => actions.onNewFile(parentFolder) },
          { id: "new-folder", label: "New Folder", disabled: !canMutate, onSelect: () => actions.onNewFolder(parentFolder) },
        ],
      },
    ];

    if (target.path) {
      sections.push({
        id: "mutate",
        items: [
          {
            id: "rename",
            label: "Rename",
            shortcut: "F2",
            disabled: !canMutate,
            onSelect: () => actions.onRename(target.path, target.directory),
          },
          {
            id: "delete",
            label: "Delete",
            destructive: true,
            disabled: !canMutate,
            onSelect: () => actions.onDelete(target.path, target.directory),
          },
        ],
      });
    }

    sections.push({
      id: "copy",
      items: [
        {
          id: "copy-path",
          label: "Copy Path",
          onSelect: () => { void copyTextToClipboard(joinCheckoutPath(cwd, target.path), "Path copied"); },
        },
        ...(target.path ? [{
          id: "copy-relative-path",
          label: "Copy Relative Path",
          onSelect: () => { void copyTextToClipboard(target.path, "Relative path copied"); },
        }] : []),
      ],
    });

    const externalItems = [
      {
        id: "reveal",
        label: revealLabel(),
        disabled: !canReveal,
        onSelect: () => { void revealInFinder(session, target.path); },
      },
      ...(!target.directory ? [
        {
          id: "outside",
          label: "Open in editor",
          disabled: !canOpenOutside,
          onSelect: () => { void openInOutsideEditor(session, target.path, files); },
        },
        ...(files ? [{
          id: "attach",
          label: "Add to Chat",
          disabled: !chatEnabled,
          onSelect: () => {
            if (chatEnabled) files.attach(target.path);
          },
        }] : []),
      ] : []),
    ];

    sections.push({
      id: "external",
      items: externalItems,
    });

    return sections;
  }

  return {
    entryMenu,
    fileMenu: (path: string) => entryMenu(path, false, false),
    popup: menu && (
      <ContextMenu
        open
        anchorRef={anchor}
        position={menu}
        ariaLabel={menu.directory ? "Folder" : "File"}
        onClose={() => setMenu(undefined)}
        sections={buildSections(menu)}
      />
    ),
  };
}
