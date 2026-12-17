import { Globe } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { PreviewTab } from "../../../api/types";
import { historyUrl } from "../../../lib/historyUrl";
import { iconUrl, proxyIconUrl, useBrowserHistory } from "./browserHistory";

/** Failed and refused icons keep the neutral tab identity, without remote fallback. */
export function SiteIcon({ tab }: { tab: Pick<PreviewTab, "url" | "private" | "favicon_url"> }) {
  const icons = useBrowserHistory((state) => state.icons);
  const declared = iconUrl(tab.favicon_url);
  const page = historyUrl(tab.url);
  const icon = declared ?? (tab.private ? null : icons.find((entry) => entry.page === page)?.icon ?? null);
  const [failed, setFailed] = useState<string | null>(null);
  /** The icon load may arrive after the tab has moved on; only the current page/icon may write history. */
  const current = useRef<{ url: string; icon: string; private: boolean } | null>(null);
  current.current = icon ? { url: tab.url, icon, private: tab.private } : null;
  useEffect(() => () => { current.current = null; }, []);
  return icon && failed !== icon ? (
    <img key={`${tab.url}|${icon}`} className="browser-tab-icon" src={proxyIconUrl(icon)} alt="" width={14} height={14}
      onLoad={() => {
        const latest = current.current;
        if (latest && !latest.private && latest.url === tab.url && latest.icon === icon) {
          useBrowserHistory.getState().remember(tab.url, icon);
        }
      }}
      onError={() => setFailed(icon)} />
  ) : <Globe size={14} aria-hidden />;
}
