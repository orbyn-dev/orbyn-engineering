import type { LucideIcon } from "lucide-react";

type DynamicIconModule = { default: LucideIcon };
type DynamicIconImports = Record<string, () => Promise<DynamicIconModule>>;

// Ordered picker choices are behavior data from the pinned reference.
export const popularIcons = ["folder-code", "code-2", "terminal", "globe-2", "server", "database", "bot", "sparkles", "smartphone", "monitor", "cloud-cog", "package", "book-open", "flask-conical", "shield-check", "rocket", "gamepad-2", "music", "image", "shopping-bag", "git-branch", "workflow", "wrench", "layers-3"];
export const emojiChoices = [
  ["💻", "Computer"], ["🛠️", "Tools"], ["🚀", "Rocket"], ["🤖", "Robot"], ["✨", "Sparkles"], ["⚡", "Lightning"], ["🌐", "Web"], ["📱", "Mobile"], ["🖥️", "Desktop"], ["⌨️", "Keyboard"], ["⚙️", "Gear"], ["🗄️", "Database"], ["☁️", "Cloud"], ["📦", "Package"], ["📚", "Books"], ["🧪", "Test tube"], ["🔒", "Lock"], ["🎮", "Game"], ["🎵", "Music"], ["🎬", "Movie"], ["🖼️", "Picture"], ["🛍️", "Shopping"], ["🔥", "Fire"], ["💡", "Idea"], ["🧩", "Puzzle"], ["📊", "Chart"], ["🧠", "Brain"], ["🦄", "Unicorn"], ["🐙", "Octopus"], ["🌱", "Seedling"],
] as const;

interface DynamicIconCatalog {
  imports: DynamicIconImports;
  names: readonly string[];
}

let catalogPromise: Promise<DynamicIconCatalog> | null = null;
let loadedCatalog: DynamicIconCatalog | null = null;
const resolvedIconCache = new Map<string, LucideIcon>();
const iconLoadPromises = new Map<string, Promise<LucideIcon | null>>();
const iconListeners = new Set<() => void>();

export function subscribeProjectIcons(listener: () => void) {
  iconListeners.add(listener);
  return () => {
    iconListeners.delete(listener);
  };
}

function loadDynamicIconCatalog(): Promise<DynamicIconCatalog> {
  if (loadedCatalog) return Promise.resolve(loadedCatalog);
  catalogPromise ??= import("lucide-react/dynamicIconImports")
    .then((mod) => {
      const imports = (mod.default ?? mod) as unknown as DynamicIconImports;
      loadedCatalog = {
        imports,
        names: Object.keys(imports).sort(),
      };
      return loadedCatalog;
    })
    .catch((error: unknown) => {
      catalogPromise = null;
      throw error;
    });
  return catalogPromise;
}

export function hasLoadedProjectIcons(): boolean {
  return loadedCatalog !== null;
}

export function getCachedProjectIcon(name: string): LucideIcon | null {
  return resolvedIconCache.get(name) ?? null;
}

export async function loadProjectIcon(name: string): Promise<LucideIcon | null> {
  const cached = resolvedIconCache.get(name);
  if (cached) return cached;
  const inflight = iconLoadPromises.get(name);
  if (inflight) return inflight;
  const pending = loadDynamicIconCatalog().then(async (catalog) => {
    const loader = Object.hasOwn(catalog.imports, name) ? catalog.imports[name] : undefined;
    if (!loader) return null;
    const mod = await loader();
    const Icon = mod?.default ?? null;
    if (Icon) {
      resolvedIconCache.set(name, Icon);
      for (const listener of iconListeners) listener();
    }
    return Icon;
  }).finally(() => {
    iconLoadPromises.delete(name);
  });
  iconLoadPromises.set(name, pending);
  return pending;
}

export async function loadInstalledProjectIcons(): Promise<readonly string[]> {
  const catalog = await loadDynamicIconCatalog();
  return catalog.names;
}

export function searchProjectIcons(query: string) {
  const normalized = query.trim().toLowerCase().replace(/\s+/g, "-");
  if (!normalized) return popularIcons;
  const pool = loadedCatalog?.names ?? popularIcons;
  return pool.filter((name) => name.includes(normalized)).slice(0, 60);
}

export const iconChoiceLabel = (name: string) => name.split("-").map((word) => word.charAt(0).toUpperCase() + word.slice(1)).join(" ");
const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });
export function pastedProjectEmoji(value: string): string | null {
  const first = graphemes.segment(value.trim())[Symbol.iterator]().next().value?.segment;
  return first && (/\p{Extended_Pictographic}/u.test(first) || /^\p{Regional_Indicator}{2}$/u.test(first) || /^[#*0-9]\uFE0F?\u20E3$/u.test(first)) ? first : null;
}
export function pickerMonogram(value: string) {
  const text = value.normalize("NFKC").trim().toUpperCase();
  const count = [...graphemes.segment(text)].length;
  const valid = text.length > 0 && text.length <= 32 && count <= 2 && /^[\p{L}\p{N}][\p{L}\p{N}\p{M}\u200C\u200D]*$/u.test(text);
  return { text, valid };
}
