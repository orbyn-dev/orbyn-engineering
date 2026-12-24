import { FileCode, Files, MessageSquare, SquareTerminal } from "lucide-react";
import type { CodeNarrowTab } from "./chromeTypes";
import "./ideDock.css";

interface NarrowIdeTabsProps {
  activeTab: CodeNarrowTab;
  terminalDisabled?: boolean;
  onSelect(tab: CodeNarrowTab): void;
}

const TABS: readonly { id: CodeNarrowTab; label: string; Icon: typeof Files }[] = [
  { id: "explorer", label: "Explorer", Icon: Files },
  { id: "editor", label: "Editor", Icon: FileCode },
  { id: "terminal", label: "Terminal", Icon: SquareTerminal },
  { id: "thread", label: "Thread", Icon: MessageSquare },
];

export function NarrowIdeTabs({ activeTab, terminalDisabled = false, onSelect }: NarrowIdeTabsProps) {
  const handleKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>, index: number) => {
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight" && event.key !== "Home" && event.key !== "End") {
      return;
    }
    const enabled = TABS.filter((tab) => !(tab.id === "terminal" && terminalDisabled));
    const currentIdx = enabled.findIndex((tab) => tab.id === TABS[index]?.id);
    if (currentIdx < 0) return;
    let nextIdx = currentIdx;
    if (event.key === "ArrowRight") nextIdx = (currentIdx + 1) % enabled.length;
    else if (event.key === "ArrowLeft") nextIdx = (currentIdx + enabled.length - 1) % enabled.length;
    else if (event.key === "Home") nextIdx = 0;
    else if (event.key === "End") nextIdx = enabled.length - 1;
    const nextTab = enabled[nextIdx];
    if (!nextTab) return;
    event.preventDefault();
    onSelect(nextTab.id);
    const list = event.currentTarget.closest('[role="tablist"]');
    list?.querySelector<HTMLButtonElement>(`[data-narrow-tab-id="${nextTab.id}"]`)?.focus();
  };

  return (
    <nav className="ide-narrow-tabs" role="tablist" aria-label="Code workspace views">
      {TABS.map(({ id, label, Icon }, index) => {
        const selected = activeTab === id;
        const disabled = id === "terminal" && terminalDisabled;
        return (
          <button
            key={id}
            type="button"
            role="tab"
            className="ide-narrow-tab"
            data-narrow-tab-id={id}
            aria-selected={selected}
            tabIndex={selected ? 0 : -1}
            disabled={disabled}
            title={disabled ? "Terminals require the Orbyn desktop app." : label}
            onKeyDown={(event) => handleKeyDown(event, index)}
            onClick={() => onSelect(id)}
          >
            <Icon size={16} aria-hidden />
            <span className="ide-narrow-tab-label">{label}</span>
          </button>
        );
      })}
    </nav>
  );
}
