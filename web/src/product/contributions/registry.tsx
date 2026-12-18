import { Component, type ReactNode } from "react";

export type ContributionSurfaceMode = "contributions" | "fallback";

export interface ContributionEntry<Props> {
  id: string;
  order: number;
  when?: (props: Props) => boolean;
  render: (props: Props) => ReactNode;
  fallback?: (props: Props) => ReactNode;
}

const CONTRIBUTION_ID_RE = /^[a-z0-9]([a-z0-9._-]*[a-z0-9])?$/;
const MAX_ID_LEN = 96;
const MODE_STORAGE_KEY = "orbyn.contributions.mode";

let modeOverride: ContributionSurfaceMode | null = null;
const isDevOrTest = () => Boolean(import.meta.env?.DEV || import.meta.env?.MODE === "test");

export function setContributionSurfaceModeForTest(mode: ContributionSurfaceMode | null): void {
  modeOverride = mode;
}

export function resolveContributionSurfaceMode(): ContributionSurfaceMode {
  if (modeOverride !== null) return modeOverride;
  try {
    if (typeof window !== "undefined" && window.localStorage.getItem(MODE_STORAGE_KEY) === "fallback") return "fallback";
  } catch { /* ignore unavailable storage */ }
  return "contributions";
}

export function validateContributionEntries<T extends Pick<ContributionEntry<never>, "id" | "order">>(
  entries: readonly T[],
  strict = isDevOrTest(),
): T[] {
  const seen = new Set<string>();
  const valid: T[] = [];
  for (const entry of entries) {
    const id: unknown = entry.id;
    const error = typeof id !== "string" || !id || id.length > MAX_ID_LEN || !CONTRIBUTION_ID_RE.test(id)
      ? `Invalid contribution id "${String(id)}"`
      : seen.has(id) ? `Duplicate contribution id "${id}"` : null;
    if (error) {
      if (strict) throw new Error(error);
      console.error(error);
      continue;
    }
    seen.add(id as string);
    valid.push(entry);
  }
  return valid;
}

export function orderContributions<T extends Pick<ContributionEntry<never>, "id" | "order">>(entries: readonly T[]): T[] {
  return [...entries].sort((a, b) => a.order - b.order || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
}

class FallbackSafetyBoundary extends Component<{ id: string; children: ReactNode }, { failed: boolean }> {
  override state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  override componentDidCatch(error: Error): void { console.error(`Contribution "${this.props.id}" fallback failed:`, error); }
  override render(): ReactNode { return this.state.failed ? null : this.props.children; }
}

interface BoundaryProps { id: string; resetKey?: unknown; fallback?: () => ReactNode; children: ReactNode }
interface BoundaryState { failed: boolean; prevId: string; prevResetKey: unknown }

export class ContributionErrorBoundary extends Component<BoundaryProps, BoundaryState> {
  override state: BoundaryState = { failed: false, prevId: this.props.id, prevResetKey: this.props.resetKey };
  static getDerivedStateFromError(): Partial<BoundaryState> { return { failed: true }; }
  static getDerivedStateFromProps(props: BoundaryProps, state: BoundaryState): Partial<BoundaryState> | null {
    if (props.id !== state.prevId || !Object.is(props.resetKey, state.prevResetKey)) {
      return { failed: false, prevId: props.id, prevResetKey: props.resetKey };
    }
    return null;
  }
  override componentDidCatch(error: Error): void { console.error(`Contribution "${this.props.id}" failed:`, error); }
  override render(): ReactNode {
    if (!this.state.failed) return this.props.children;
    if (!this.props.fallback) return null;
    try {
      return <FallbackSafetyBoundary id={this.props.id}>{this.props.fallback()}</FallbackSafetyBoundary>;
    } catch (error) {
      console.error(`Contribution "${this.props.id}" fallback failed:`, error);
      return null;
    }
  }
}

function ContributionSlot<Props>({ entry, props }: { entry: ContributionEntry<Props>; props: Props }) {
  return entry.when && !entry.when(props) ? null : <>{entry.render(props)}</>;
}

export function ContributionHost<Props>({ entry, props, resetKey }: { entry: ContributionEntry<Props>; props: Props; resetKey?: unknown }) {
  return (
    <ContributionErrorBoundary key={entry.id} id={entry.id} resetKey={resetKey} fallback={entry.fallback ? () => entry.fallback!(props) : undefined}>
      <ContributionSlot entry={entry} props={props} />
    </ContributionErrorBoundary>
  );
}
