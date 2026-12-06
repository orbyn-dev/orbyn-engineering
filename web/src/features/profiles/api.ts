import { useEffect, useState } from "react";
import { ApiFailure, request } from "../../api/client";
import { forgetKept } from "../../lib/keptData";
import { useAsync } from "../../lib/useAsync";
import { PROFILE_LIMIT, type ApplyProfileAnswer, type ApplyBody, type Profile, type ProfileCheck, type ProfileDraft, type ProfileList, type ProfilesApi } from "./contract";

const q = encodeURIComponent;
const isMissing = (error: unknown) => error instanceof ApiFailure && error.status === 404;
const isObject = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const isProfileLike = (value: unknown): value is Record<string, unknown> => isObject(value) && typeof value.id === "string";

/**
 * The real client for the routes of docs/execution-profiles-and-library.md, Part 1. `GET /api/profiles` answers a `ProfileList`
 * (`profiles`, `limit`, and optional `default_profile_id`); `404` is "this service has no profiles" and is answered as `null`
 * with no error, so nothing draws. Every write is Person-class (`personKey.ts`): `request` adds the key. A profile id in a path is encoded and
 * only ever one the list gave. Crew routes answer 404 with Crew Preview off: the Settings page is hidden then too.
 */
const http: ProfilesApi = {
  async list(signal) {
    try {
      const raw = await request<unknown>("GET", "/api/profiles", undefined, signal);
      if (!isObject(raw) || !Array.isArray(raw.profiles)) return null;
      return {
        profiles: raw.profiles.filter(isProfileLike) as unknown as Profile[],
        limit: typeof raw.limit === "number" ? raw.limit : PROFILE_LIMIT,
        ...(typeof raw.default_profile_id === "string" ? { default_profile_id: raw.default_profile_id } : {}),
      };
    } catch (error) {
      if (isMissing(error)) return null;
      throw error;
    }
  },
  check: (draft, signal) => request<ProfileCheck>("POST", "/api/profiles/check", draft, signal),
  create: async (draft: ProfileDraft) => {
    try {
      return await request<Profile>("POST", "/api/profiles", draft);
    } finally {
      forgetKept("profiles:");
    }
  },
  update: async (id, draft, seenRevision) => {
    try {
      return await request<Profile>("PATCH", `/api/profiles/${q(id)}`, { ...draft, seen_revision: seenRevision });
    } finally {
      forgetKept("profiles:");
    }
  },
  async remove(id) {
    try {
      await request<unknown>("DELETE", `/api/profiles/${q(id)}`);
    } finally {
      forgetKept("profiles:");
    }
  },
  setDefault: async (profileId) => {
    try {
      return await request<ProfileList>("PUT", "/api/profiles/default", { profile_id: profileId });
    } finally {
      forgetKept("profiles:");
    }
  },
  applyToThread: (threadId, body: ApplyBody) => request<ApplyProfileAnswer>("PUT", `/api/threads/${q(threadId)}/profile`, body),
  applyToCrew: (crewId, body) => request<ApplyProfileAnswer>("POST", "/api/crew/profile/apply", { crew_id: crewId, ...body }),
};

let current: ProfilesApi = http;
let version = 0;
/** Whether the service has the feature: read once per client, so the composer and Settings ask the service one time. */
let probe: Promise<boolean> | null = null;
const listeners = new Set<() => void>();

// Dev only: `#/preview/profiles` installs the mock so the screens can be seen before the routes exist. In a production build the flag
// is false, this branch is dead code and the mock is never emitted.
if (__ORBYN_PREVIEWS__ && typeof location !== "undefined" && location.hash.startsWith("#/preview/profiles")) {
  void import("../../../mock/profiles").then((module) => setProfilesApi(module.createProfilesMock({ delayMs: 300 })));
}

export const profilesApi = (): ProfilesApi => current;

/** Tests and the dev-only preview install the mock here; `null` puts the real client back. */
export function setProfilesApi(next: ProfilesApi | null): void {
  forgetKept("profiles:");
  current = next ?? http;
  probe = null;
  version += 1;
  for (const listener of listeners) listener();
}

/** Changes when the client is swapped, so a screen reads again from the new one. */
export function useApiVersion(): number {
  const [seen, setSeen] = useState(version);
  useEffect(() => {
    const listener = () => setSeen(version);
    listeners.add(listener);
    listener();
    return () => { listeners.delete(listener); };
  }, []);
  return seen;
}

/** `true` once the service answered the list; `false` while asking, on `404`, and on any failure (the feature stays hidden, no error). */
export function useProfilesOffered(): boolean {
  const seen = useApiVersion();
  const [offered, setOffered] = useState(false);
  useEffect(() => {
    let live = true;
    probe ??= profilesApi().list().then((list) => list !== null, () => false);
    void probe.then((answer) => { if (live) setOffered(answer); });
    return () => { live = false; };
  }, [seen]);
  return offered;
}

/** The profile list. `list` is `null` while loading and when the service reports no profiles feature. The read is latest-wins (`useAsync`). */
export function useProfiles(enabled = true): { list: ProfileList | null; error: ApiFailure | null; settled: boolean; reload(): void } {
  const seen = useApiVersion();
  const read = useAsync(`profiles:${seen}`, (signal) => profilesApi().list(signal), { enabled, keep: true, staleMs: 60_000 });
  return {
    list: read.status === "ready" ? read.data : null,
    error: read.status === "error" ? read.error : null,
    settled: read.status !== "loading",
    reload: read.reload,
  };
}
