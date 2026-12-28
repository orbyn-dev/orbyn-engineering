import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { SaveFailure } from "../hostSave";
import type { Include, RunPageModel } from "./reportTypes";

type Copy = { kind: "copied"; at: string } | { kind: "failed" } | null;

export function useReceipt(task: string, pull: number | null, model: RunPageModel) {
  return useMemo(() => JSON.stringify([task, pull, { ...model, generatedAt: undefined }]), [task, pull, model]);
}

/** A path or retry belongs to just one report. A new panel is also a new
 * interaction, even if a previous native dialog still has a pending reply. */
export function usePublication(task: string, pull: number | null, model: RunPageModel) {
  const receipt = useReceipt(task, pull, model);
  const [saved, setSaved] = useState(false);
  const [where, setWhere] = useState<{ path: string; at: Date } | null>(null);
  const [failure, setFailure] = useState<{ why: SaveFailure | null; chosen: Include } | null>(null);
  const [copy, setCopy] = useState<Copy>(null);
  const [panel, show] = useState(false);
  const pending = useRef<symbol | null>(null);
  const generation = useRef(Symbol());
  useLayoutEffect(() => {
    setSaved(false);
    setWhere(null);
    setFailure(null);
    setCopy(null);
    return () => { generation.current = Symbol(); pending.current = null; };
  }, [receipt]);
  const setPanel = (open: boolean) => {
    generation.current = Symbol();
    if (open) setFailure(null);
    show(open);
  };
  const beginSave = (preview: boolean) => {
    if (pending.current !== null) return;
    if (!preview) setPanel(false);
    const stamp = generation.current;
    pending.current = stamp;
    return () => {
      if (pending.current !== stamp) return false;
      pending.current = null;
      return stamp === generation.current;
    };
  };
  return { saved, setSaved, where, setWhere, failure, setFailure, copy, setCopy, panel, setPanel, beginSave, generation };
}
