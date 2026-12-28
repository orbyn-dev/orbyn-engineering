import { useEffect, useState } from "react";
import type { PermissionDecision } from "../../../generated/PermissionDecision";
import type { ToolsPermission } from "../../../generated/ToolsPermission";
import { NativeButton, NativeSelect } from "../../../ui/native";
import { plain } from "../model";
import { NotVerified, ValueText, type PaneProps } from "./ToolsShared";

const NONE = "None";

const coordinate = (value: number | null): string => (value === null ? "" : String(value));

const validCoordinate = (text: string, min: number, max: number): number | null => {
  if (text.trim() === "") return null;
  const value = Number(text);
  return Number.isFinite(value) && value >= min && value <= max ? value : null;
};

export function LocationPane({ state, busy, canWrite, onChange }: PaneProps) {
  const location = state.location;
  const [place, setPlace] = useState(location.place ?? NONE);
  const [latitude, setLatitude] = useState(coordinate(location.latitude));
  const [longitude, setLongitude] = useState(coordinate(location.longitude));
  useEffect(() => {
    setPlace(location.place ?? NONE);
    setLatitude(coordinate(location.latitude));
    setLongitude(coordinate(location.longitude));
  }, [location.place, location.latitude, location.longitude]);
  if (!state.controls.includes("location")) return null;
  const named = location.place !== null && !location.places.includes(location.place)
    ? [location.place, ...location.places]
    : location.places;
  const places = [NONE, ...named.filter((one) => one !== NONE)];
  const unknown = location.latitude === null || location.longitude === null;
  const lat = validCoordinate(latitude, -90, 90);
  const lng = validCoordinate(longitude, -180, 180);
  const canSet = place === NONE && lat !== null && lng !== null;
  const choose = (next: string) => {
    setPlace(next);
    if (next === NONE) {
      onChange({ type: "location", place: null });
    } else {
      setLatitude("");
      setLongitude("");
      onChange({ type: "location", place: next });
    }
  };
  return (
    <>
      <NotVerified />
      <div className="dt-row">
        <div className="dt-row-label"><b>Place</b><small>Used by maps and location APIs on the device</small></div>
        {canWrite ? (
          <NativeSelect
            className="dt-select"
            ariaLabel="Place"
            value={place}
            disabled={busy}
            options={places.map((one) => ({ value: one, label: one }))}
            onChange={choose}
          />
        ) : <ValueText value={place} />}
      </div>
      <div className="dt-row">
        <div className="dt-row-label">
          <b>Coordinates</b>
          {unknown ? <ValueText value={null} /> : null}
          {canWrite && place !== NONE ? <small>Choose None in Place to enter coordinates.</small> : null}
        </div>
        {canWrite ? (
          <div className="dt-row-side dt-coords">
            <label className="dt-coord-field">
              <span>Latitude</span>
              <input
                className="dt-input dt-input-coord"
                value={latitude}
                disabled={busy || place !== NONE}
                onChange={(event) => setLatitude(event.target.value)}
              />
            </label>
            <label className="dt-coord-field">
              <span>Longitude</span>
              <input
                className="dt-input dt-input-coord"
                value={longitude}
                disabled={busy || place !== NONE}
                onChange={(event) => setLongitude(event.target.value)}
              />
            </label>
            <NativeButton
              size="sm"
              variant="ghost"
              disabled={busy || !canSet}
              onClick={() => {
                if (lat === null || lng === null) return;
                onChange({ type: "location", place: null, latitude: lat, longitude: lng });
              }}
            >
              Set
            </NativeButton>
          </div>
        ) : <ValueText value={unknown ? null : `${location.latitude}, ${location.longitude}`} />}
      </div>
    </>
  );
}

const DECISIONS: readonly { decision: PermissionDecision; label: string }[] = [
  { decision: "reset", label: "Ask" },
  { decision: "grant", label: "Allow" },
  { decision: "revoke", label: "Deny" },
];

const decisionLabel = (decision: PermissionDecision | null): string | null =>
  DECISIONS.find((one) => one.decision === decision)?.label ?? null;

export function PermissionsPane({ state, busy, canWrite, onChange }: PaneProps) {
  if (!state.controls.includes("permissions")) return null;
  const unknown = state.permissions.some((one) => one.decision === null || one.asked_once === null);
  return (
    <>
      <NotVerified />
      {unknown ? <p className="dt-note">Orbyn can’t read these back from the device.</p> : null}
      {state.permissions.map((permission) => (
        <PermissionRow
          key={`${permission.app}:${permission.id}`}
          permission={permission}
          busy={busy}
          canWrite={canWrite}
          onChange={onChange}
        />
      ))}
    </>
  );
}

function PermissionRow({ permission, busy, canWrite, onChange }: {
  permission: ToolsPermission;
  busy: boolean;
  canWrite: boolean;
  onChange(change: { type: "permission"; app: string; id: string; decision: PermissionDecision }): void;
}) {
  const app = plain(permission.app, 40);
  const secondary = permission.decision === null || permission.asked_once === null
    ? `${app} · Unknown`
    : permission.asked_once ? `${app} · asked once` : app;
  return (
    <div className="dt-row" role="group" aria-label={permission.name}>
      <div className="dt-row-label">
        <b>{plain(permission.name, 40)}</b>
        <small>{secondary}</small>
      </div>
      {canWrite ? (
        <div className="dt-seg" role="group" aria-label={`${permission.name} permission`}>
          {DECISIONS.map(({ decision, label }) => (
            <button
              key={decision}
              type="button"
              aria-pressed={permission.decision === decision}
              title={decision === "reset" ? "Reset: the app asks again" : undefined}
              disabled={busy}
              onClick={() => onChange({ type: "permission", app: permission.app, id: permission.id, decision })}
            >
              {label}
            </button>
          ))}
        </div>
      ) : <ValueText value={decisionLabel(permission.decision)} />}
    </div>
  );
}
