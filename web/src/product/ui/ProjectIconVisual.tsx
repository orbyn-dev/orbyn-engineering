import { FolderCode, type LucideIcon } from "lucide-react";
import { useEffect, useSyncExternalStore } from "react";
import "./ProjectIconVisual.css";
import type { ProjectIconOverride } from "../../generated/ProjectIconOverride";
import { getCachedProjectIcon, loadProjectIcon, subscribeProjectIcons } from "../projects/projectIconChoices";

const STATIC_PROJECT_ICONS = new Map<string, LucideIcon>([
  ["folder-code", FolderCode],
]);

function resolveStaticOrCachedIcon(name: string): LucideIcon | null {
  return STATIC_PROJECT_ICONS.get(name) ?? getCachedProjectIcon(name);
}

/** A received name selects a package-owned loader, never a URL or executable code. */
function NamedProjectIcon({ name, size }: { name: string; size: number }) {
  const resolved = useSyncExternalStore(
    subscribeProjectIcons,
    () => resolveStaticOrCachedIcon(name),
    () => resolveStaticOrCachedIcon(name),
  );
  useEffect(() => {
    if (resolved) return;
    void loadProjectIcon(name).catch(() => { /* The known fallback remains visible when a package chunk cannot load. */ });
  }, [name, resolved]);
  const Icon = resolved ?? FolderCode;
  return <Icon size={size} aria-hidden />;
}

/** Structured identity only; independent of image caches, workspace state and badges. */
export function ProjectIconVisual({ icon, size = 20, className = "" }: {
  icon: ProjectIconOverride;
  size?: number;
  className?: string;
}) {
  const colorClass = icon.kind === "emoji" ? null : `project-color-${icon.color}`;
  const classes = ["project-icon-visual", colorClass, className].filter(Boolean).join(" ");
  return <span className={classes}
    style={{ width: size, height: size, fontSize: size,
      color: icon.kind === "emoji" ? undefined : "var(--tint)",
      borderRadius: icon.kind === "monogram" ? "25%" : undefined,
      background: icon.kind === "monogram" ? "color-mix(in srgb, currentColor 14%, transparent)" : undefined }} aria-hidden>
    {icon.kind === "lucide" ? <NamedProjectIcon name={icon.name} size={size} /> : icon.kind === "emoji" ? icon.emoji : <svg viewBox="0 0 100 100" width={size} height={size} style={{ overflow: "hidden", fontFamily: "var(--font-mono)" }}>
      <text x="50" y="50" dominantBaseline="central" textAnchor="middle" fill="currentColor" fontSize="52" fontWeight="700"
        textLength={[...new Intl.Segmenter(undefined, { granularity: "grapheme" }).segment(icon.text)].length === 1 ? 38 : 75}
        lengthAdjust="spacingAndGlyphs">{icon.text}</text>
    </svg>}
  </span>;
}
