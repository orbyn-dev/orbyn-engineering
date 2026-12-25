import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createDevicesMock, createDevicesPlannedMock, stateFixture } from "../../../mock/devices";
import { auditA11y } from "../crew/shared/a11yAudit.test-support";
import { useUi } from "../../product/state/ui";
import { DevicesPanel } from "./DevicesPanel";
import { setDevicesApi } from "./api";
import { setDevicesPlannedApi } from "./planned";
import type { DeviceState } from "./contract";
import { stateLabel } from "./model";

afterEach(() => { cleanup(); setDevicesApi(null); setDevicesPlannedApi(null); vi.unstubAllGlobals(); });

/** The Devices panel in each state the service reports, audited for names, heading order, ids and references. */
describe("the Devices panel passes the structural audit in every device state", () => {
  const states: DeviceState[] = ["booted", "shutdown", "booting", "frozen", "crashed"];
  it.each(states)("%s", async (state) => {
    const device = stateFixture(state);
    setDevicesApi(createDevicesMock({ devices: [device] }));
    setDevicesPlannedApi(createDevicesPlannedMock());
    useUi.setState({ devices: { open: [device.id], active: device.id, names: {}, float: null } });
    const { container } = render(<DevicesPanel />);
    await screen.findByRole("region", { name: "Devices" });
    await screen.findByText(stateLabel(state), { selector: ".dev-meta" });
    await waitFor(() => expect(screen.queryByText("Reading what this device can do…")).toBeNull());
    expect(auditA11y(container)).toEqual([]);
  });
});
