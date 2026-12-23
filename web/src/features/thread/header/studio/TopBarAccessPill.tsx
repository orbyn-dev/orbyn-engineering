import { Info, Settings, Shield, ShieldOff } from "lucide-react";
import { useState } from "react";
import type { EngineStatus, PermissionMode, Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { ACCESS, neverAsks, offeredModes, oneModeLabel, oneModeReason, shownAccess } from "../../../../product/composer/access";
import { isUnmanaged, unmanagedReason } from "../../../../product/engines/unmanaged";
import { useConnectionKind } from "../../../../product/state/connection";
import { navigate } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { engineById, useWorkspace } from "../../../../product/state/workspace";
import { Menu, type MenuItem } from "../../../../ui/Menu";
import { Presence } from "../../../../ui/Presence";
import { api } from "../../api";

export interface EffectiveAccessBoundary {
  label: string;
  shield: PermissionMode | "unmanaged";
  tone: "safe" | "warn";
  description: string;
  unmanaged: boolean;
  oneMode: boolean;
  effective: PermissionMode;
}

/** Derives the thread's truthful access boundary using the same helpers as ComposerContext. */
export function resolveAccessBoundary(
  thread: Pick<Thread, "engine" | "lifecycle">,
  engine: EngineStatus | null,
): EffectiveAccessBoundary {
  const unmanaged = isUnmanaged(engine);
  const saved: PermissionMode = thread.lifecycle?.permission_mode ?? "full_access";
  const effective = shownAccess(engine, saved);
  const engineName = engine?.name ?? thread.engine;
  const oneMode = !unmanaged && neverAsks(engine);

  if (unmanaged) {
    return {
      label: "Unmanaged",
      shield: "unmanaged",
      tone: "warn",
      description: unmanagedReason(engine),
      unmanaged: true,
      oneMode: false,
      effective,
    };
  }

  if (oneMode) {
    return {
      label: "No approvals",
      shield: "no_approvals",
      tone: "warn",
      description: `${oneModeLabel(engineName)} — ${oneModeReason(engine?.id ?? thread.engine, engineName)}`,
      unmanaged: false,
      oneMode: true,
      effective,
    };
  }

  const mode = ACCESS[effective];
  return {
    label: mode.label,
    shield: effective,
    tone: effective === "full_access" ? "warn" : "safe",
    description: mode.description,
    unmanaged: false,
    oneMode: false,
    effective,
  };
}

/**
 * Always-visible desktop access shield pill in ThreadTopBar.
 * Displays the thread's real permission boundary and opens a real access popover menu.
 */
export function TopBarAccessPill({
  thread,
  onToggleDetails,
}: {
  thread: Thread;
  onToggleDetails?: () => void;
}) {
  const engine = useWorkspace((state) => engineById(state.engines.data, thread.engine));
  const putThread = useWorkspace((state) => state.putThread);
  const pushToast = useUi((state) => state.pushToast);
  const offline = useConnectionKind() === "offline";
  const [anchor, setAnchor] = useState<{ x: number; y: number; trigger: HTMLButtonElement } | null>(null);
  const [saving, setSaving] = useState(false);

  const boundary = resolveAccessBoundary(thread, engine);
  const busy = thread.active_run !== null;
  const Icon = boundary.tone === "warn" ? ShieldOff : Shield;

  const pickMode = async (mode: PermissionMode) => {
    if (saving || busy || offline || !thread.lifecycle) return;
    if (mode === boundary.effective) {
      setAnchor(null);
      return;
    }
    setSaving(true);
    try {
      const updated = await api.patchThread(thread.id, { permission_mode: mode });
      putThread(updated);
      setAnchor(null);
    } catch (failure: unknown) {
      pushToast(`Couldn't change access. ${toFailure(failure).message}`);
    } finally {
      setSaving(false);
    }
  };

  const disabledReason = offline
    ? "Unavailable while offline."
    : busy
      ? "Available after the current run finishes."
      : !thread.lifecycle
        ? "Access mode isn't available for this thread yet."
        : null;

  const buildItems = (): MenuItem[] => {
    const modeItems: MenuItem[] = !boundary.unmanaged && !boundary.oneMode
      ? offeredModes(engine).map((mode) => {
          const ModeIcon = ACCESS[mode].icon;
          // Keep items focusable while `saving` is true so keyboard focus never drops to document.body.
          const disabled = disabledReason !== null;
          return {
            label: ACCESS[mode].label,
            icon: <ModeIcon size={14} aria-hidden />,
            selected: mode === boundary.effective,
            keepOpen: true,
            radio: true,
            disabled,
            title: disabledReason ?? ACCESS[mode].description,
            onSelect: () => void pickMode(mode),
          };
        })
      : [];

    const actions: MenuItem[] = [
      ...(onToggleDetails
        ? [
            {
              label: "Thread details",
              icon: <Info size={14} aria-hidden />,
              separatorBefore: modeItems.length > 0,
              onSelect: onToggleDetails,
            },
          ]
        : []),
      {
        label: "Chat & Threads settings",
        icon: <Settings size={14} aria-hidden />,
        separatorBefore: modeItems.length > 0 && !onToggleDetails,
        onSelect: () => navigate({ name: "settings", section: "chat" }),
      },
    ];

    return [...modeItems, ...actions];
  };

  return (
    <>
      <button
        type="button"
        className="studio-access-pill"
        data-access-shield={boundary.shield}
        data-tone={boundary.tone}
        aria-label={`Access: ${boundary.label}`}
        aria-haspopup="menu"
        aria-expanded={anchor !== null}
        title={boundary.description}
        onClick={(event) => {
          if (anchor) {
            setAnchor(null);
            return;
          }
          const rect = event.currentTarget.getBoundingClientRect();
          setAnchor({ x: rect.left, y: rect.bottom + 4, trigger: event.currentTarget });
        }}
      >
        <Icon size={13} aria-hidden />
        <span className="studio-access-label">{boundary.label}</span>
      </button>
      <Presence>
        {anchor ? (
          <Menu
            trigger={anchor.trigger}
            x={anchor.x}
            y={anchor.y}
            label="Thread access"
            heading="Thread access"
            footer={boundary.unmanaged || boundary.oneMode ? boundary.description : undefined}
            items={buildItems()}
            onClose={() => setAnchor(null)}
          />
        ) : null}
      </Presence>
    </>
  );
}
