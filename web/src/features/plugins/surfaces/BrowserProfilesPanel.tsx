import { useEffect, useRef, useState } from "react";
import { Plus } from "lucide-react";
import { listBrowserProfiles } from "../../../api/endpoints/plugins";
import type { BrowserProfile } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Loading } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { StatusPill } from "../../../ui/native";
import {
  clearBrowserProfile,
  createBrowserProfile,
  deleteBrowserProfile,
  renameBrowserProfile,
} from "../api";

const NAME_SHOWN = 80;
const SAID_SHOWN = 200;
const SHORT_ID_LIMIT = 12;
const MIN_ID_TAG = 6;

const graphemeSegmenter =
  typeof Intl?.Segmenter === "function"
    ? new Intl.Segmenter(undefined, { granularity: "grapheme" })
    : null;

const segmentsOf = (text: string): string[] =>
  graphemeSegmenter
    ? Array.from(graphemeSegmenter.segment(text), (entry) => entry.segment)
    : Array.from(text);

const normalizeSpace = (text: string): string => text.trim().replace(/\s+/g, " ");

const cap = (text: string, limit: number) => {
  const units = segmentsOf(text);
  return units.length > limit ? `${units.slice(0, Math.max(0, limit - 1)).join("")}…` : text;
};

type ProfileLabel = { shown: string; title: string };

function uniqueIdTags(ids: string[]): string[] {
  const unitLists = ids.map((id) => segmentsOf(id));
  const maxLen = Math.max(0, ...unitLists.map((units) => units.length));
  if (maxLen <= SHORT_ID_LIMIT && new Set(ids).size === ids.length) {
    return ids;
  }

  let suffixMatch: { len: number; tags: string[] } | null = null;
  let prefixMatch: { len: number; tags: string[] } | null = null;

  for (let len = MIN_ID_TAG; len <= maxLen; len++) {
    const suffixTags = unitLists.map((units) =>
      units.length > len + 1 ? `…${units.slice(-len).join("")}` : units.join(""),
    );
    if (new Set(suffixTags).size === ids.length) suffixMatch = { len, tags: suffixTags };

    const prefixTags = unitLists.map((units) =>
      units.length > len + 1 ? `${units.slice(0, len).join("")}…` : units.join(""),
    );
    if (new Set(prefixTags).size === ids.length) prefixMatch = { len, tags: prefixTags };

    if (suffixMatch || prefixMatch) break;
  }

  if (suffixMatch) return suffixMatch.tags;
  if (prefixMatch) return prefixMatch.tags;
  if (new Set(ids).size === ids.length) return ids;
  return ids.map((id, index) => `${id}#${index + 1}`);
}

function profileLabels(profiles: BrowserProfile[]): Map<string, ProfileLabel> {
  const entries = profiles.map((profile) => {
    const full = profile.name.trim() || profile.id;
    return { profile, full, base: cap(full, NAME_SHOWN) };
  });

  const byBase = new Map<string, typeof entries>();
  for (const entry of entries) {
    const key = normalizeSpace(entry.base);
    const list = byBase.get(key) ?? [];
    list.push(entry);
    byBase.set(key, list);
  }

  const out = new Map<string, ProfileLabel>();
  const tagged = new Set<string>();
  const allTags = uniqueIdTags(entries.map((entry) => entry.profile.id));

  for (const group of byBase.values()) {
    const only = group[0];
    if (group.length === 1 && only) {
      out.set(only.profile.id, { shown: only.base, title: only.full });
      continue;
    }
    const tags = uniqueIdTags(group.map((entry) => entry.profile.id));
    group.forEach((entry, index) => {
      const tag = tags[index] ?? entry.profile.id;
      out.set(entry.profile.id, {
        shown: `${entry.base} (${tag})`,
        title: `${entry.full} (${tag})`,
      });
      tagged.add(entry.profile.id);
    });
  }

  for (let pass = 0; pass < entries.length; pass++) {
    const shownCounts = new Map<string, number>();
    for (const label of out.values()) {
      const key = normalizeSpace(label.shown);
      shownCounts.set(key, (shownCounts.get(key) ?? 0) + 1);
    }

    let changed = false;
    entries.forEach((entry, index) => {
      const current = out.get(entry.profile.id);
      if (!current || (shownCounts.get(normalizeSpace(current.shown)) ?? 0) <= 1) return;
      if (tagged.has(entry.profile.id)) return;
      const tag = allTags[index] ?? entry.profile.id;
      out.set(entry.profile.id, {
        shown: `${entry.base} (${tag})`,
        title: `${entry.full} (${tag})`,
      });
      tagged.add(entry.profile.id);
      changed = true;
    });
    if (!changed) break;
  }

  return out;
}

function profilesOf(data: unknown): BrowserProfile[] {
  if (!Array.isArray(data)) return [];
  return data.flatMap((entry: unknown) => {
    if (entry === null || typeof entry !== "object") return [];
    const { id, name, in_use } = entry as Record<string, unknown>;
    return typeof id === "string" && typeof name === "string"
      ? [{ id, name, in_use: in_use === true }]
      : [];
  });
}

type Step = { kind: "clear" | "delete" | "rename"; profile: BrowserProfile };

function NewProfileRow({ onDone, onCancel }: { onDone(): void; onCancel(): void }) {
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<string | null>(null);
  const pending = useRef(false);
  const field = useRef<HTMLInputElement>(null);
  useEffect(() => {
    field.current?.focus();
  }, []);

  const create = async () => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setSaid(null);
    try {
      await createBrowserProfile(name);
      onDone();
    } catch (failure) {
      setSaid(cap(toFailure(failure).message, SAID_SHOWN));
      pending.current = false;
      setBusy(false);
    }
  };

  return (
    <div role="row" className="set-tr bp-row">
      <span role="cell" className="bp-name">
        <input
          ref={field}
          type="text"
          aria-label="Profile name"
          autoComplete="off"
          spellCheck={false}
          value={name}
          aria-invalid={said ? true : undefined}
          disabled={busy}
          onChange={(event) => setName(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") {
              event.preventDefault();
              void create();
            }
            if (event.key === "Escape") {
              event.stopPropagation();
              if (!pending.current) onCancel();
            }
          }}
        />
        {said ? (
          <div className="field-error" role="alert">
            {said}
          </div>
        ) : null}
      </span>
      <span role="cell" className="t3">
        New
      </span>
      <span role="cell" className="bp-acts">
        <Button small tone="primary" busy={busy} onClick={() => void create()}>
          Create
        </Button>
        <Button small tone="quiet" disabled={busy} onClick={onCancel}>
          Cancel
        </Button>
      </span>
    </div>
  );
}

function RenameDialog({
  profile,
  shown,
  onClose,
  onRenamed,
}: {
  profile: BrowserProfile;
  shown: string;
  onClose(): void;
  onRenamed(name: string): void;
}) {
  const [value, setValue] = useState(profile.name);
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<string | null>(null);
  const pending = useRef(false);
  const next = value.trim();

  const save = async () => {
    if (pending.current || !next) return;
    if (next === profile.name) {
      onClose();
      return;
    }
    pending.current = true;
    setBusy(true);
    setSaid(null);
    try {
      const renamed = await renameBrowserProfile(profile.id, next);
      onRenamed(renamed.name);
    } catch (failure) {
      setSaid(cap(toFailure(failure).message, SAID_SHOWN));
      pending.current = false;
      setBusy(false);
    }
  };

  return (
    <Dialog
      title={`Rename the profile ${shown}?`}
      busy={busy}
      onClose={onClose}
      footer={
        <>
          <Button disabled={busy} onClick={onClose}>
            Cancel
          </Button>
          <Button tone="primary" busy={busy} disabled={!next} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <form
        className="rename-form"
        onSubmit={(event) => {
          event.preventDefault();
          void save();
        }}
      >
        <input
          className="dialog-field"
          aria-label="Profile name"
          data-dialog-focus
          value={value}
          autoComplete="off"
          spellCheck={false}
          disabled={busy}
          aria-invalid={said ? true : undefined}
          onFocus={(event) => event.currentTarget.select()}
          onChange={(event) => {
            setValue(event.target.value);
            setSaid(null);
          }}
        />
        {said ? (
          <p className="field-error" role="alert">
            {said}
          </p>
        ) : null}
      </form>
    </Dialog>
  );
}

/**
 * Browser profiles table + dialogs owned by Plugins (`#/plugins/browser`).
 */
export function BrowserProfilesPanel({ headingId }: { headingId?: string }) {
  const pushToast = useUi((state) => state.pushToast);
  const read = useAsync("browser-profiles", (signal) => listBrowserProfiles(signal), {
    keep: true,
  });
  const [adding, setAdding] = useState(false);
  const [step, setStep] = useState<Step | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const pending = useRef(false);
  const newProfileBtnRef = useRef<HTMLButtonElement>(null);
  const restoreNewProfileFocusRef = useRef<"immediate" | "after-refresh" | null>(null);

  const profiles = read.status === "ready" ? profilesOf(read.data) : [];
  const labels = profileLabels(profiles);
  const labelFor = (profile: BrowserProfile): ProfileLabel =>
    labels.get(profile.id) ?? {
      shown: cap(profile.name.trim() || profile.id, NAME_SHOWN),
      title: profile.name.trim() || profile.id,
    };
  const renaming = step?.kind === "rename" ? step.profile : null;

  useEffect(() => {
    const mode = restoreNewProfileFocusRef.current;
    if (adding || !mode || !newProfileBtnRef.current) return;
    if (mode === "after-refresh" && read.refreshing) return;
    restoreNewProfileFocusRef.current = null;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement) {
      newProfileBtnRef.current.focus();
    }
  }, [adding, read.refreshing, read.status, profiles.length]);

  const renamed = (profile: BrowserProfile, name: string) => {
    pushToast(
      `Renamed the profile ${labelFor(profile).shown} to ${cap(name.trim() || name, NAME_SHOWN)}.`,
    );
    setStep(null);
    read.reload();
  };

  const confirm = async ({ kind, profile }: Step) => {
    if (pending.current) return;
    pending.current = true;
    setRefused(null);
    const { shown } = labelFor(profile);
    try {
      if (kind === "clear") await clearBrowserProfile(profile.id);
      else await deleteBrowserProfile(profile.id);
      pushToast(
        kind === "clear" ? `Cleared the profile ${shown}.` : `Deleted the profile ${shown}.`,
      );
      read.reload();
    } catch (failure) {
      setRefused(cap(toFailure(failure).message, SAID_SHOWN));
    } finally {
      pending.current = false;
    }
  };

  return (
    <>
      <p className="setting-line-desc">
        Profiles keep cookies and sign-ins across Browser tabs, one tab at a time. Tabs without a
        profile start fresh.
      </p>
      {refused ? (
        <div className="set-banner err" role="alert">
          <div>{refused}</div>
          <div className="set-banner-end">
            <Button small onClick={() => setRefused(null)}>
              Dismiss
            </Button>
          </div>
        </div>
      ) : null}
      <div className="bp-head" id={headingId} tabIndex={headingId ? -1 : undefined}>
        <span className="set-grp">Profiles</span>
        {read.status === "ready" && profiles.length > 0 && !adding ? (
          <Button ref={newProfileBtnRef} small icon={<Plus size={13} aria-hidden />} onClick={() => setAdding(true)}>
            New profile
          </Button>
        ) : null}
      </div>
      {read.status === "loading" ? <Loading label="Loading browser profiles" rows={2} /> : null}
      {read.status === "error" ? (
        <div className="set-banner err" role="alert">
          <div>
            {cap(`Couldn’t read the browser profiles. ${read.error.message}`, SAID_SHOWN + 40)}
          </div>
          <div className="set-banner-end">
            <Button small onClick={read.reload}>
              Try again
            </Button>
          </div>
        </div>
      ) : null}
      {read.status === "ready" && profiles.length === 0 && !adding ? (
        <div className="set-empty">
          <b>No profiles yet</b>
          <Button ref={newProfileBtnRef} icon={<Plus size={13} aria-hidden />} onClick={() => setAdding(true)}>
            New profile
          </Button>
        </div>
      ) : null}
      {read.status === "ready" && (profiles.length > 0 || adding) ? (
        <div className="set-tbl bp-table" role="table" aria-label="Browser profiles">
          <div role="row" className="set-tr h bp-row">
            <span role="columnheader">Profile</span>
            <span role="columnheader">Status</span>
            <span role="columnheader" aria-label="Actions" />
          </div>
          {adding ? (
            <NewProfileRow
              onCancel={() => {
                restoreNewProfileFocusRef.current = "immediate";
                setAdding(false);
              }}
              onDone={() => {
                restoreNewProfileFocusRef.current = "after-refresh";
                setAdding(false);
                read.reload();
              }}
            />
          ) : null}
          {profiles.map((profile) => {
            const { shown, title } = labelFor(profile);
            return (
              <div role="row" className="set-tr bp-row" key={profile.id}>
                <span role="cell" className="bp-name">
                  <b title={title}>{shown}</b>
                </span>
                <span role="cell">
                  {profile.in_use ? (
                    <StatusPill tone="waiting" label="Open in a tab" />
                  ) : (
                    <span className="t3">Not open</span>
                  )}
                </span>
                <span role="cell" className="bp-acts">
                  <Button
                    small
                    tone="quiet"
                    aria-label={`Rename ${shown}`}
                    onClick={() => setStep({ kind: "rename", profile })}
                  >
                    Rename…
                  </Button>
                  <Button
                    small
                    tone="quiet"
                    aria-label={`Clear ${shown}`}
                    onClick={() => setStep({ kind: "clear", profile })}
                  >
                    Clear…
                  </Button>
                  <Button
                    small
                    tone="quiet"
                    aria-label={`Delete ${shown}`}
                    onClick={() => setStep({ kind: "delete", profile })}
                  >
                    Delete…
                  </Button>
                </span>
              </div>
            );
          })}
        </div>
      ) : null}
      {step?.kind === "clear" ? (
        <ConfirmDialog
          title={`Clear the profile ${labelFor(step.profile).shown}?`}
          tone="danger"
          cancelFocus
          confirmLabel="Clear profile"
          onClose={() => setStep(null)}
          onConfirm={() => confirm(step)}
        >
          <p>Removes cookies, storage, and history while keeping the profile name. Can’t be undone.</p>
        </ConfirmDialog>
      ) : null}
      {step?.kind === "delete" ? (
        <ConfirmDialog
          title={`Delete the profile ${labelFor(step.profile).shown}?`}
          tone="danger"
          cancelFocus
          confirmLabel="Delete profile"
          onClose={() => setStep(null)}
          onConfirm={() => confirm(step)}
        >
          <p>Removes this profile and all stored data from this device. Can’t be undone.</p>
        </ConfirmDialog>
      ) : null}
      {renaming ? (
        <RenameDialog
          profile={renaming}
          shown={labelFor(renaming).shown}
          onClose={() => setStep(null)}
          onRenamed={(name) => renamed(renaming, name)}
        />
      ) : null}
    </>
  );
}
