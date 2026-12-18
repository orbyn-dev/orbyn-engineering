import type { ReactNode } from "react";
import { ChevronRight } from "lucide-react";
import { useNow } from "../../../../lib/useNow";
import type { NeedsItem } from "../model";

/** Expanding a request never acts on it. In particular, approval stays on the native confirmation path. */
export function DecisionTitle({ item, children }: { item: NeedsItem; children: ReactNode }) {
  const now = useNow(item.since !== null, 60_000);
  const age = item.since === null || !Number.isFinite(item.since) ? null : Math.max(0, Math.floor((now - item.since) / 60_000));
  const primary = item.actions.find((action) => action.primary) ?? item.actions[0];
  return <details className="ny-preview">
    <summary><ChevronRight size={14} className="ny-preview-chevron" aria-hidden="true" />{children}</summary>
    <div className="ny-m">
      {item.since !== null && age !== null ? <time dateTime={new Date(item.since).toISOString()}>
        {age < 1 ? "Just now" : age < 60 ? `${age} min ago` : new Date(item.since).toLocaleString()}
      </time> : null}
      {item.kind === "approval" && !item.thread ? <span>Approve allows this command once. Deny keeps it blocked.</span>
        : primary ? <span>Next step · {primary.label}</span> : null}
      {item.kind === "could_not_start" ? <span>{item.title}</span> : null}
    </div>
  </details>;
}
