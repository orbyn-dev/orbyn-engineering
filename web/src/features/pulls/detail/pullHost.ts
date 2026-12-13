import { createContext } from "react";
import type { PullRequestDetail } from "../../../api/types";
import { forgeName } from "../../../product/pulls/labels";

type Detail = PullRequestDetail | null | undefined;
export const PullHost = createContext<Detail>(null);

export const scopedHost = (detail: Detail) => detail?.forge === "azure" || detail?.forge === "forgejo";

export const reviewHead = (detail: Detail) => scopedHost(detail) ? detail?.head_sha ?? undefined : undefined;

export const hostName = (detail: Detail) => detail?.forge === "azure" ? "Azure DevOps"
  : detail?.forge === "forgejo" ? "Forgejo" : forgeName(detail?.pull.url);

// Existing GitHub and GitLab services predate the capabilities response.
export function allows(detail: Detail, action: string) {
  if (scopedHost(detail) && !detail?.head_sha && ["review", "comment", "reply", "merge"].includes(action)) return false;
  return detail?.capabilities?.includes(action) ?? !scopedHost(detail);
}

export function hostLink(detail: Detail) {
  if (!detail) return null;
  if (!scopedHost(detail)) return detail.pull.url;
  try {
    const url = new URL(detail.pull.url);
    if (url.protocol !== "https:" || url.username || url.password) return null;
    const azure = detail.forge === "azure";
    if (azure && url.host !== "dev.azure.com") return null;
    const suffix = (azure ? "/pullrequest/" : "/pulls/") + detail.pull.number;
    return url.pathname.replace(/\/$/, "").endsWith(suffix) ? url.href : null;
  } catch {
    return null;
  }
}
