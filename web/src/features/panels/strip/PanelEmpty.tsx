import { PanelRight } from "lucide-react";
import type { BuiltinTab, RightTab } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { tabOf } from "./tabs";

/** A side panel with no tab open: concise heading and one primary action. */
export function PanelEmpty({ onOpen, gitless = false }: { onOpen(tab: RightTab): void; gitless?: boolean }) {
  const primary: BuiltinTab = gitless ? "terminal" : "diff";
  const { label, icon: Icon } = tabOf(primary);
  return (
    <div className="panel-empty">
      <PanelRight size={22} aria-hidden />
      <h4>{gitless ? "Not a Git repository" : "No open tabs"}</h4>
      <div className="panel-empty-choices">
        <Button small tone="primary" icon={<Icon size={14} aria-hidden />} onClick={() => onOpen(primary)}>
          Open {label}
        </Button>
      </div>
    </div>
  );
}
