import { routeHref, useRoute } from "../../../product/state/route";
import { settingsLink } from "../settingsLink";

const destinations = {
  general: [
    ["Appearance", "appearance-theme"],
    ["Readability", "appearance-interface-size"],
    ["Notifications", "general-thread-notifications"],
    ["App & power", "general-keep-the-computer-awake-during-runs"],
    ["Chat", "chat-chat-width"],
  ],
  maintenance: [
    ["Updates", "maintenance-check-for-updates"],
    ["Storage", "maintenance-database"],
    ["Diagnostics", "maintenance-diagnostics"],
    ["Support", "maintenance-triage"],
  ],
  providers: [
    ["Providers", "providers-index-head"],
    ["Saved logins", "providers-prefer-saved-login"],
    ["Harness APIs", "harness-providers"],
    ["Git & PRs", "source-control-writing-style"],
    ["Worktrees", "source-control-start-from-origin"],
    ["Issue trackers", "source-control-issue-trackers"],
  ],
} as const;

export function SettingsJumps({ section }: { section: keyof typeof destinations }) {
  const route = useRoute();
  return (
    <nav className="settings-jumps" aria-label="On this page">
      {destinations[section].map(([label, id]) => {
        const href = routeHref(settingsLink(route, section, id));
        return (
          <a key={id} href={href} onClick={(event) => {
            // Reopening the current address does not emit a hash change.
            if (window.location.hash !== href || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
            const target = event.currentTarget.closest(".settings-body")?.querySelector<HTMLElement>(`#${id}`);
            if (!target) return;
            target.dispatchEvent(new Event("reveal-setting", { bubbles: true }));
            requestAnimationFrame(() => {
              target.scrollIntoView?.({ block: "center" });
              target.focus({ preventScroll: true });
            });
          }}>{label}</a>
        );
      })}
    </nav>
  );
}
