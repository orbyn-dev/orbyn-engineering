import { useEffect, useRef } from "react";
import type { DeviceUsageSummary } from "../../api/types";
import { formatTokens } from "../../lib/format";
import { NativeButton, StatusPill } from "../../ui/native";
import { deviceShares, formatOsLabel, formatPercent, formatSyncAge, formatUsd } from "./usageModel";

const STALE_DEVICE_MS = 24 * 60 * 60 * 1000;

export function UsageDevices({
  devices,
  selectedDevice,
  metric,
  now,
  nameOf,
  onSelectDevice,
}: {
  devices: readonly DeviceUsageSummary[];
  selectedDevice: string;
  metric: "cost" | "tokens";
  now: number;
  nameOf(engine: string): string;
  onSelectDevice(device: string): void;
}) {
  const headingRef = useRef<HTMLHeadingElement>(null);
  const pendingResetFocus = useRef(false);

  useEffect(() => {
    if (selectedDevice !== "all" || !pendingResetFocus.current) return;
    pendingResetFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      headingRef.current?.focus({ preventScroll: true });
    }
  }, [selectedDevice]);

  if (devices.length <= 1) return null;
  const shares = deviceShares(devices, metric);

  return (
    <section className="usage-section" aria-label="Connected computers">
      <div className="usage-section-head">
        <h2 ref={headingRef} tabIndex={-1}>Connected computers</h2>
        <span className="usage-devices-meta">{devices.length} computers synced via relay</span>
        {selectedDevice !== "all" ? (
          <NativeButton
            size="sm"
            variant="secondary"
            onClick={() => {
              pendingResetFocus.current = true;
              onSelectDevice("all");
            }}
          >
            Show all computers
          </NativeButton>
        ) : null}
      </div>
      <div className="usage-table">
        <table aria-label="Connected computers">
          <thead>
            <tr>
              <th>Computer</th>
              <th>OS</th>
              <th>Last synced</th>
              <th>Providers</th>
              <th>Share</th>
              <th>Cost</th>
              <th>Tokens</th>
            </tr>
          </thead>
          <tbody>
            {devices.map((device) => {
              const deviceTarget = device.is_self ? "local" : device.device_id;
              const isSelected =
                selectedDevice === deviceTarget ||
                (device.is_self && (selectedDevice === "local" || selectedDevice === device.device_id));
              const scannedAtMs = Date.parse(device.scanned_at);
              const isStale = !Number.isNaN(scannedAtMs) && now - scannedAtMs > STALE_DEVICE_MS;
              const share = shares.get(device.device_id) ?? 0;
              return (
                <tr
                  key={device.device_id}
                  className="usage-device-row"
                  data-selected={isSelected ? "" : undefined}
                >
                  <td>
                    <span className="usage-device-name-wrap">
                      <button
                        type="button"
                        className="usage-device-btn"
                        aria-pressed={isSelected}
                        onClick={() => onSelectDevice(isSelected ? "all" : deviceTarget)}
                      >
                        {device.device_name}
                      </button>
                      {device.is_self ? <StatusPill tone="idle" label="This computer" /> : null}
                      {isStale ? <StatusPill tone="waiting" label="Stale" /> : null}
                    </span>
                  </td>
                  <td>{formatOsLabel(device.os)}</td>
                  <td>{formatSyncAge(device.scanned_at, now)}</td>
                  <td>
                    <div className="usage-device-engines">
                      {device.engines.length > 0
                        ? device.engines.map((id) => (
                            <StatusPill key={id} tone="idle" label={nameOf(id)} />
                          ))
                        : "—"}
                    </div>
                  </td>
                  <td>
                    <div className="usage-device-share">
                      <span className="usage-device-share-track" aria-hidden="true">
                        <span
                          className="usage-device-share-fill"
                          style={{ width: `${Math.min(100, Math.max(0, share * 100)).toFixed(1)}%` }}
                        />
                      </span>
                      <span>{formatPercent(share)}</span>
                    </div>
                  </td>
                  <td>{device.total_cost === null ? "Unpriced" : formatUsd(device.total_cost)}</td>
                  <td>{formatTokens(device.total_tokens)}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}
