import { createContext, useContext, type ReactNode } from "react";

export const SettingRowIds = createContext<(title: string) => string | undefined>(() => undefined);

/** One row of a settings group: what it is on the left, its control on the right. */
export function SettingRow({
  title,
  tag,
  settingId: explicitId,
  description,
  note,
  error,
  inlineAlert,
  actions,
  stacked,
  muted,
  subordinate,
  children,
}: {
  title: string;
  /** Drawn beside the title in the row's heading, such as the pill a row behind a setting carries. */
  tag?: ReactNode;
  settingId?: string;
  description?: ReactNode;
  /** A second muted line under the description, in the same size. */
  note?: ReactNode;
  /** Says why this row's own save failed, in the row that failed (.field-error, as the frames draw a field error). */
  error?: ReactNode;
  /** Inline failure alert and recovery details paired directly with the row's action controls. */
  inlineAlert?: ReactNode;
  actions?: ReactNode;
  /** Puts the control under the label, for one that needs the full width. */
  stacked?: boolean;
  /** Dims the row's text when its control is disabled by another setting. */
  muted?: boolean;
  /** Indents a child row underneath its parent setting. */
  subordinate?: boolean;
  children?: ReactNode;
}) {
  const settingId = useContext(SettingRowIds)(title) ?? explicitId;
  return (
    <div
      className={stacked ? "setting-line setting-line-stacked" : "setting-line"}
      id={settingId}
      tabIndex={settingId ? -1 : undefined}
      data-muted={muted || undefined}
      data-subordinate={subordinate || undefined}
    >
      <div className="setting-line-text">
        <div className="setting-line-heading">
          <span className="setting-line-title">{title}</span>
          {tag}
        </div>
        {description ? <span className="setting-line-desc">{description}</span> : null}
        {note ? <span className="setting-line-desc">{note}</span> : null}
        {error ? <p className="field-error" role="alert">{error}</p> : null}
        {inlineAlert}
      </div>
      {children || actions ? <div className="setting-line-control">{actions}{children}</div> : null}
    </div>
  );
}

/** A group of rows. With no title the rows stand alone, as the settings frames draw them. */
export function SettingGroup({
  id,
  tabIndex,
  title,
  description,
  ariaLabel,
  ariaLabelledBy,
  dataUpdateState,
  children,
}: {
  id?: string;
  tabIndex?: number;
  title?: ReactNode;
  description?: ReactNode;
  ariaLabel?: string;
  ariaLabelledBy?: string;
  dataUpdateState?: string;
  children: ReactNode;
}) {
  return (
    <section
      id={id}
      tabIndex={tabIndex}
      className="setting-group"
      aria-label={ariaLabel}
      aria-labelledby={ariaLabelledBy}
      data-update-state={dataUpdateState}
    >
      {title ? <h2>{title}</h2> : null}
      {description ? <div className="setting-group-desc">{description}</div> : null}
      <div className="setting-list">{children}</div>
    </section>
  );
}
