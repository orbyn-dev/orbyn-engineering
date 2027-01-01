import { Plus, X, type LucideIcon } from "lucide-react";
import { memo, type FocusEvent as ReactFocusEvent, type KeyboardEvent, type MouseEvent as ReactMouseEvent, type PointerEvent as ReactPointerEvent, type ReactNode, type RefObject } from "react";
import type { RightTab } from "../../../product/state/ui";
import { viewportBounds } from "../../../ui/usePopover";
import { panelMenuRect } from "../usePanelShortcuts";
import { slotShift, type TabDrag } from "./tabDrag";

export interface PanelTabMeta {
  label: string;
  title?: string;
  hideIcon?: boolean;
  icon: LucideIcon;
  iconNode?: ReactNode;
  ariaLabel?: string;
  dirty?: boolean;
  waiting?: number;
  badge?: number;
}

export interface PanelTabItem extends PanelTabMeta {
  id: RightTab;
  domId?: string;
}

interface SharedTabBarProps {
  stripRef?: RefObject<HTMLElement | null>;
  listRef?: RefObject<HTMLDivElement | null>;
  drag?: TabDrag | null;
  onStartDrag?: (id: RightTab) => (event: ReactPointerEvent<HTMLElement>) => void;
  wasDrag?: () => boolean;
  plusRef?: RefObject<HTMLButtonElement | null>;
  plusOpen?: boolean;
  plusAttention?: boolean;
}

export interface ShownTabBarProps extends SharedTabBarProps {
  tabs?: never;
  shown: readonly RightTab[];
  active: RightTab | null;
  tabMeta(id: RightTab): PanelTabMeta;
  domId(id: RightTab): string;
  panelPrefix?: string;
  onSelectTab(id: RightTab): void;
  onCloseTab(id: RightTab): void;
  onTabKey?: (event: KeyboardEvent<HTMLDivElement>) => void;
  onTabContextMenu?(id: RightTab, x: number, y: number): void;
  onTogglePlus?(rect: DOMRect): void;
  endControls?: ReactNode;
}

export interface ItemsTabBarProps extends SharedTabBarProps {
  shown?: never;
  tabs: readonly PanelTabItem[];
  activeTab: RightTab | null;
  tabIdPrefix?: string;
  onSelect(id: RightTab): void;
  onClose(id: RightTab): void;
  onKeyDown?: (event: KeyboardEvent<HTMLDivElement>) => void;
  onContextMenu?(id: RightTab, event: ReactMouseEvent<HTMLElement>): void;
  onTogglePlus?(event: ReactMouseEvent<HTMLButtonElement>): void;
  end?: ReactNode;
}

export type PanelTabBarProps = ShownTabBarProps | ItemsTabBarProps;

function normalizeProps(props: PanelTabBarProps) {
  if (props.tabs !== undefined) {
    const { onContextMenu, onTogglePlus } = props;
    return {
      items: props.tabs.map((item) => ({ ...item, keyId: item.domId ?? item.id })),
      active: props.activeTab,
      idPrefix: props.tabIdPrefix ?? "context-tab-",
      controlsPrefix: props.tabIdPrefix ? props.tabIdPrefix.replace(/tab-$/, "") : undefined,
      onSelect: props.onSelect,
      onClose: props.onClose,
      onKeyDown: props.onKeyDown,
      onContextMenu: onContextMenu ? (id: RightTab, event: ReactMouseEvent<HTMLElement>) => onContextMenu(id, event) : undefined,
      onTogglePlus: onTogglePlus ? (event: ReactMouseEvent<HTMLButtonElement>) => onTogglePlus(event) : undefined,
      endControls: props.end,
    };
  }
  const { onTabContextMenu, onTogglePlus, panelPrefix } = props;
  const prefix = panelPrefix ? (panelPrefix.endsWith("-") ? panelPrefix : `${panelPrefix}-`) : undefined;
  return {
    items: props.shown.map((id) => ({ id, ...props.tabMeta(id), keyId: props.domId(id) })),
    active: props.active,
    idPrefix: `${prefix ?? "context-"}tab-`,
    controlsPrefix: prefix,
    onSelect: props.onSelectTab,
    onClose: props.onCloseTab,
    onKeyDown: props.onTabKey,
    onContextMenu: onTabContextMenu ? (id: RightTab, event: ReactMouseEvent<HTMLElement>) => { event.preventDefault(); onTabContextMenu(id, event.clientX, event.clientY); } : undefined,
    onTogglePlus: onTogglePlus ? (event: ReactMouseEvent<HTMLButtonElement>) => onTogglePlus(panelMenuRect(event.currentTarget)) : undefined,
    endControls: props.endControls,
  };
}

const TAB_REVEAL_PAD = 4;

/** Reveals the whole focused or active tab pill inside `.ctx-tabs`, clear of scroll edges and adjacent controls. */
export function revealPanelTab(
  listEl: HTMLElement | null,
  tabItem: HTMLElement | null,
  focusTarget?: HTMLElement | null,
) {
  if (!listEl || !tabItem) return;
  if (listEl.clientWidth === 0) {
    tabItem.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    return;
  }
  const scrollTarget = tabItem.offsetWidth > listEl.clientWidth && focusTarget ? focusTarget : tabItem;
  const listRect = listEl.getBoundingClientRect?.();
  const targetRect = scrollTarget.getBoundingClientRect?.();
  let left: number;
  let targetWidth: number;
  if (scrollTarget === tabItem && (tabItem.offsetParent === listEl || !listRect?.width || !targetRect?.width)) {
    left = tabItem.offsetLeft;
    targetWidth = tabItem.offsetWidth;
  } else if (listRect && targetRect && listRect.width > 0 && targetRect.width > 0) {
    const { scale } = viewportBounds();
    left = (targetRect.left - listRect.left) / scale + listEl.scrollLeft;
    targetWidth = targetRect.width / scale;
  } else {
    scrollTarget.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    return;
  }
  const maxScroll = Math.max(0, listEl.scrollWidth - listEl.clientWidth);
  const right = left + targetWidth;
  const pad = Math.min(TAB_REVEAL_PAD, Math.max(0, Math.floor((listEl.clientWidth - targetWidth) / 2)));
  let nextScrollLeft = listEl.scrollLeft;
  if (left - pad < listEl.scrollLeft || targetWidth >= listEl.clientWidth) {
    nextScrollLeft = left - pad;
  } else if (right + pad > listEl.scrollLeft + listEl.clientWidth) {
    nextScrollLeft = right + pad - listEl.clientWidth;
  }
  nextScrollLeft = Math.min(maxScroll, Math.max(0, nextScrollLeft));
  if (nextScrollLeft !== listEl.scrollLeft) {
    listEl.scrollLeft = nextScrollLeft;
  }
}

/** Browser-style 44px tab strip shared by the thread panel and file panel. */
export const PanelTabBar = memo(function PanelTabBar(props: PanelTabBarProps) {
  const { stripRef, listRef, drag = null, onStartDrag, wasDrag, plusRef, plusOpen = false, plusAttention = false } = props;
  const { items, active, idPrefix, controlsPrefix, onSelect, onClose, onKeyDown, onContextMenu, onTogglePlus, endControls } = normalizeProps(props);

  const handleTabsFocus = (event: ReactFocusEvent<HTMLDivElement>) => {
    const target = event.target;
    if (!(target instanceof HTMLElement) || target === event.currentTarget) return;
    const tabItem = target.closest<HTMLElement>(".ctx-tab");
    if (!tabItem || !event.currentTarget.contains(tabItem)) return;
    revealPanelTab(event.currentTarget, tabItem, target);
  };

  return (
    <header ref={stripRef} className="ctx-strip">
      <div ref={listRef} className="ctx-tabs" role={items.length > 0 ? "tablist" : undefined} aria-label={items.length > 0 ? "Panel tabs" : undefined} onFocus={handleTabsFocus} onKeyDown={onKeyDown}>
        {items.map((item, at) => {
          const { id, keyId, label, icon: Icon, dirty } = item;
          const waiting = item.waiting ?? item.badge;
          const selected = active === id;
          const dragging = drag?.id === id;
          const shift = drag && !dragging ? slotShift(at, drag.from, drag.to, drag.width > 0 ? drag.width + 2 : undefined) : 0;
          const ariaLabel = item.ariaLabel ?? (dirty ? `${label}, unsaved changes` : waiting !== undefined && waiting > 0 ? `${label}, ${waiting} request${waiting === 1 ? "" : "s"} waiting` : label);
          return (
            <div
              key={id}
              className="ctx-tab"
              data-tab={id}
              data-selected={selected || undefined}
              data-dragging={dragging || undefined}
              data-shifted={shift !== 0 ? "" : undefined}
              style={drag ? (dragging ? { transform: `translate(${drag.dx}px, ${drag.dy}px)` } : { transform: `translateX(${shift}px)` }) : undefined}
              onContextMenu={onContextMenu ? (event) => onContextMenu(id, event) : undefined}
              onAuxClick={(event) => { if (event.button === 1) { event.preventDefault(); onClose(id); } }}
            >
              <button
                type="button"
                role="tab"
                className="ctx-tab-btn"
                id={`${idPrefix}${keyId}`}
                title={item.title ?? label}
                aria-label={ariaLabel}
                aria-selected={selected}
                aria-controls={selected && controlsPrefix ? `${controlsPrefix}${keyId}` : undefined}
                tabIndex={selected ? 0 : -1}
                onPointerDown={onStartDrag?.(id)}
                onClick={() => { if (!wasDrag?.() && !selected) onSelect(id); }}
              >
                {item.hideIcon ? null : item.iconNode ?? <Icon size={12} aria-hidden />}
                <span className="ctx-tab-label">{label}</span>
                {waiting !== undefined && waiting > 0 ? <span className="ctx-count" aria-hidden>{waiting}</span> : null}
              </button>
              <button
                type="button"
                className="ctx-tab-close"
                aria-label={`Close ${label}`}
                title={`Close ${label}`}
                tabIndex={-1}
                onClick={(event) => { event.stopPropagation(); onClose(id); }}
              >
                <X size={11} aria-hidden />
              </button>
            </div>
          );
        })}
        {drag ? <span className="ctx-ins" aria-hidden style={{ left: drag.insertLeft - 1 }} /> : null}
      </div>
      {onTogglePlus ? (
        <button
          ref={plusRef}
          type="button"
          className="ctx-add"
          aria-description={plusAttention ? "Attention needed in open tabs" : undefined}
          data-attention={plusAttention || undefined}
          title="Open a tab"
          aria-label="Open a tab"
          aria-haspopup="menu"
          aria-expanded={plusOpen}
          data-open={plusOpen || undefined}
          onClick={onTogglePlus}
        >
          <Plus size={14} aria-hidden />
          {plusAttention ? <span className="ctx-add-attn" aria-hidden="true" /> : null}
        </button>
      ) : null}
      <div className="ctx-end">{endControls}</div>
    </header>
  );
});
