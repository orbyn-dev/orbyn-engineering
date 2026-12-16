import { Square } from "lucide-react";
import { listBrowserProfiles, listThreadServers, stopThreadServer } from "../api";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { IconButton } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";

/** Reachable servers from this thread's processes, and pages opened before. */
export function StartView({
  threadId,
  onOpen,
  profile,
  setProfile,
  isPrivate,
}: {
  threadId: string;
  onOpen(url: string): void;
  profile: string;
  setProfile(id: string): void;
  isPrivate: boolean;
}) {
  const profiles = useAsync("browser-profiles", (signal) =>
    listBrowserProfiles(signal),
  );
  const servers = useAsync(`servers:${threadId}`, (signal) =>
    listThreadServers(threadId, signal),
  );
  const recent = useUi((state) => state.recentUrls);
  const pushToast = useUi((state) => state.pushToast);
  const list = servers.data ?? [];
  return (
    <div className="browser-start">
      <h3>No preview yet</h3>
      <p>Type a URL above, or run a dev script.{list.length === 0 ? " Browser-ready localhost servers running when you open this tab are listed here." : ""}</p>
      {isPrivate ? <p>This tab is private: its pages stay out of your history.</p> : null}
      {profiles.data && profiles.data.length > 0 ? (
        <label className="browser-profile">
          Profile
          <NativeSelect
            ariaLabel="Profile"
            value={profile}
            options={[
              { value: "", label: "None, ends with the tab" },
              ...profiles.data.map((entry) => ({ value: entry.id, label: entry.name, disabled: entry.in_use })),
            ]}
            onChange={setProfile}
          />
        </label>
      ) : null}
      {list.length > 0 ? (
        <ul aria-label="Local servers">
          {list.map((server) => (
            <li key={server.port}>
              <button type="button" onClick={() => onOpen(`http://localhost:${server.port}`)}>
                localhost:{server.port} <span>{server.process}</span>
              </button>
              {server.in_checkout ? (
                <IconButton
                  label={`Stop localhost:${server.port}`}
                  onClick={() => {
                    stopThreadServer(threadId, server.pid).then(servers.reload, (failure: unknown) =>
                      pushToast(`Couldn't stop it. ${toFailure(failure).message}`),
                    );
                  }}
                >
                  <Square size={12} aria-hidden />
                </IconButton>
              ) : null}
            </li>
          ))}
        </ul>
      ) : null}
      {list.length > 0 ? <p>Listed when this tab opened. Open a new tab to look again.</p> : null}
      {!isPrivate && recent.length > 0 ? (
        <ul aria-label="Recent pages">
          {recent.map((url) => (
            <li key={url}>
              <button type="button" onClick={() => onOpen(url)}>
                {url}
              </button>
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
