import { WorkerTranscript } from "./WorkerTranscript";
import { Globe, GitFork, Link2, Plug } from "lucide-react";
import { DROPPED_OUTPUT_LABEL, argEntries, callLabel, isDroppedOutputNotice, plain, pluralize, subagentEffort, subagentModel, subagentTask, isWebAddress, hostOf } from "../../tools/toolCalls";
import { BlockHead, Kvs } from "./BlockParts";
import { InspectItem } from "./InspectItem";
import type { BlockContext } from "./types";

/** A fetched page. */
export function fetchBlock({ item, body, out, showInBrowser, timing }: BlockContext) {
  const url = typeof body.url === "string" ? body.url : null;
  const dropped = isDroppedOutputNotice(out);
  return (
    <div className="cb">
      <BlockHead lead={<Globe size={14} />}>{url ? hostOf(url) : "Page"}</BlockHead>
      {url ? <Kvs rows={[["URL", url]]} /> : null}
      {dropped ? (
        <div className="co mute tool-empty" data-find-skip>
          {DROPPED_OUTPUT_LABEL}
        </div>
      ) : out ? (
        <div className="co sans">{plain(out)}</div>
      ) : null}
      <div className="cf">
        {timing()}
        {url ? (
          <>
            {isWebAddress(url) ? (
              <button type="button" className="bt" onClick={() => showInBrowser(url)}>
                <Globe size={14} aria-hidden />
                <span>Open in Browser</span>
              </button>
            ) : null}
            <button type="button" className="bt" onClick={() => void navigator.clipboard?.writeText(url)}>
              <Link2 size={14} aria-hidden />
              <span>Copy link</span>
            </button>
          </>
        ) : null}
        <InspectItem item={item} />
      </div>
    </div>
  );
}

/** A connector call: its arguments and result. */
export function mcpBlock({ item, cwd, out, timing }: BlockContext) {
  const label = callLabel(item, cwd);
  const rows = argEntries(item);
  const dropped = isDroppedOutputNotice(out);
  return (
    <div className="cb">
      <BlockHead lead={<Plug size={14} />}>
        {label.verb} · {label.object}
      </BlockHead>
      {rows.length ? <Kvs rows={rows} /> : null}
      {dropped ? (
        <div className="co mute tool-empty" data-find-skip>
          {DROPPED_OUTPUT_LABEL}
        </div>
      ) : out ? (
        <div className="co sans">{plain(out)}</div>
      ) : null}
      <div className="cf">
        {timing()}
        <InspectItem item={item} />
      </div>
    </div>
  );
}

/** A subagent's model, task, result, tool count and nested activity (tc-subagent). */
export function subagentBlock({ item, origin, cwd, body, out, duration, timing, subagent }: BlockContext) {
  const name = callLabel(item, cwd).object ?? "Subagent";
  const model = subagent?.model ?? subagentModel(body);
  const effort = subagent?.effort ?? subagentEffort(body);
  const meta = [model, effort].filter(Boolean).join(" · ");
  const rows: [string, string][] = [];
  const task = subagentTask(body) ?? "";
  const dropped = isDroppedOutputNotice(out);
  if (task) rows.push(["Task", task]);
  if (out && !dropped) rows.push(["Result", plain(out)]);
  const toolCount = subagent?.toolCount ?? 0;
  if (toolCount > 0) {
    const used = [pluralize(toolCount, "tool call", "tool calls")];
    if (duration) used.push(duration);
    rows.push(["Used", used.join(" · ")]);
  }
  if (subagent?.recentTools && subagent.recentTools.length > 0) {
    rows.push(["Tools", subagent.recentTools.join(", ")]);
  }
  if (subagent?.recentText) rows.push(["Activity", subagent.recentText]);
  return (
    <div className="cb">
      <BlockHead lead={<GitFork size={14} />}>
        {name}
        {meta ? ` · ${meta}` : ""}
      </BlockHead>
      {rows.length ? <Kvs rows={rows} /> : null}
      {dropped ? (
        <div className="co mute tool-empty" data-find-skip>
          {DROPPED_OUTPUT_LABEL}
        </div>
      ) : null}
      <div className="cf">
        {timing()}
        <WorkerTranscript parentId={origin.threadId} callId={item.callId} agent={subagent} task={task} />
        <InspectItem item={item} />
      </div>
    </div>
  );
}
