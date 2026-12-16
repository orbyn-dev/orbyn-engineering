import { PanelRight } from "lucide-react";
import type { BuiltinTab, RightTab } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { tabOf } from "./tabs";

/** The four choices the empty panel offers. */
const CHOICES: readonly BuiltinTab[] = ["diff", "terminal", "browser", "activity"];

/** A side panel with no tab open: concise heading, muted hint, and quick-open choices. */
export function PanelEmpty({ onOpen, gitless = false }: { onOpen(tab: RightTab): void; gitless?: boolean }) {
  return (
    <div className="panel-empty">
      <PanelRight size={22} aria-hidden />
      <h4>Open a workspace tool</h4>
      <p className="panel-empty-hint">Inspect changes, run commands, preview apps, or follow activity.</p>
      <div className="panel-empty-choices">
        {CHOICES.map((id) => {
          const { label, icon: Icon } = tabOf(id);
          return (
            <Button key={id} small icon={<Icon size={14} aria-hidden />} disabled={gitless && id === "diff"} onClick={() => onOpen(id)}>
              {label}
            </Button>
          );
        })}
      </div>
      {gitless ? <div className="xg-nogit">Not a Git repository.</div> : null}
    </div>
  );
}
