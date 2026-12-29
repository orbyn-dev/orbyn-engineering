import { GitFork, MessageSquare, Bot } from "lucide-react";
import type { Thread } from "../../api/types";
import { routeHref } from "../../product/state/route";
import { useWorkspace } from "../../product/state/workspace";
import { relationLabel } from "./model";
import "./family.css";

/** One quiet line in the header of a thread made from another: "Fork of <parent>". Nothing for any other thread. */
export function FamilyLine({ thread }: { thread: Thread }) {
  const parentId = thread.lifecycle?.parent_thread_id ?? null;
  const parent = useWorkspace((state) => (parentId ? state.threads[parentId] : undefined));
  const relation = relationLabel(thread.lifecycle?.relation);
  if (!parent || !relation) return null;
  const Icon = thread.lifecycle?.relation === "subagent" ? Bot : (thread.lifecycle?.relation === "side" || thread.lifecycle?.relation === "side_chat") ? MessageSquare : GitFork;
  return (
    <span className="page-sub-item fam-line">
      <Icon size={13} aria-hidden />
      {relation} of{" "}
      <a href={routeHref({ name: "thread", id: parent.id })} title={parent.title}>
        {parent.title}
      </a>
    </span>
  );
}
