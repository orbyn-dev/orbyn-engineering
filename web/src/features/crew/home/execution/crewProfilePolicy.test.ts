import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CrewExecutionPolicy } from "../../../../generated/CrewExecutionPolicy";
import type { ProjectCrewProfile as WireProjectCrewProfile } from "../../../../generated/ProjectCrewProfile";
import * as channel from "../crewChannelApi";
import {
  continuousExecutionPolicy,
  effectiveChiefWakeCeiling,
  isSupportedExecutionPolicy,
  isUnsupportedExecutionPolicy,
} from "./crewExecutionPolicy";
import { fromWireProjectProfile, toWireProjectProfile } from "../crewProfileCodec";
import {
  buildDefaultProjectProfile,
  DEFAULT_CREW_GLOBAL,
  useCrewProfiles,
} from "../crewProfileStore";
import { sanitizeProjects } from "../crewProfileSanitize";

const GLOBAL = { ...DEFAULT_CREW_GLOBAL, turnLimit: 20 };
const UNKNOWN_POLICY = { version: 2, mode: "adaptive" } as CrewExecutionPolicy;

const baseWire = (overrides: Partial<WireProjectCrewProfile> = {}): WireProjectCrewProfile => ({
  ...toWireProjectProfile(buildDefaultProjectProfile("p-app", GLOBAL, "ready"), GLOBAL),
  ...overrides,
});

const legacyWire = (turnBudget = 20): WireProjectCrewProfile => {
  const wire = baseWire({ turn_budget: turnBudget });
  delete wire.execution_policy;
  delete wire.chief_wake_ceiling;
  return wire;
};

beforeEach(() => {
  useCrewProfiles.setState({
    global: { ...GLOBAL, roles: GLOBAL.roles.map((role) => ({ ...role })) },
    projects: {},
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("Crew continuous-only execution policy and wake ceiling codec", () => {
  it("defaults new projects to continuous v1 with a 20-wake ceiling and round-trips both fields", () => {
    const profile = buildDefaultProjectProfile("p-new", GLOBAL, "ready");
    expect(profile.executionPolicy).toEqual({ version: 1, mode: "continuous" });
    expect(profile.chiefWakeCeiling).toBe(20);
    const wire = toWireProjectProfile(profile, GLOBAL);
    expect(wire.execution_policy).toEqual({ version: 1, mode: "continuous" });
    expect(wire.chief_wake_ceiling).toBe(20);
    const parsed = fromWireProjectProfile(wire, GLOBAL);
    expect(parsed.executionPolicy).toEqual({ version: 1, mode: "continuous" });
    expect(parsed.chiefWakeCeiling).toBe(20);
    expect(isSupportedExecutionPolicy(parsed.executionPolicy)).toBe(true);
  });

  it("upgrades legacy finite wire records cleanly to continuous and preserves wake ceiling fallback", () => {
    const legacyFiniteWire = baseWire({
      execution_policy: { version: 1, mode: "finite" } as CrewExecutionPolicy,
      turn_budget: 20,
      chief_wake_ceiling: 20,
    });
    const upgraded = fromWireProjectProfile(legacyFiniteWire, GLOBAL);
    expect(upgraded.executionPolicy).toEqual({ version: 1, mode: "continuous" });
    expect(upgraded.useGlobalDefaults).toBe(true);
    expect(toWireProjectProfile(upgraded, GLOBAL).execution_policy).toEqual({ version: 1, mode: "continuous" });

    const parsed = fromWireProjectProfile(legacyWire(40), GLOBAL);
    expect(parsed.executionPolicy).toBeUndefined();
    expect(parsed.chiefWakeCeiling).toBeUndefined();
    expect(effectiveChiefWakeCeiling(parsed, 40)).toBe(40);
    expect(toWireProjectProfile(parsed, GLOBAL).chief_wake_ceiling).toBe(40);
  });

  it.each(["finite", "continuous"])("keeps global inheritance for a legacy bare %s policy", (mode) => {
    const wire = legacyWire();
    // Older records predate the versioned wire type.
    wire.execution_policy = mode as unknown as CrewExecutionPolicy;
    const parsed = fromWireProjectProfile(wire, GLOBAL);
    expect(parsed.useGlobalDefaults).toBe(true);
    expect(parsed.executionPolicy).toEqual(continuousExecutionPolicy());
    expect(toWireProjectProfile(parsed, GLOBAL).chief_wake_ceiling).toBe(20);
  });

  it("preserves an unknown future policy verbatim on read and omits it on other saves", () => {
    const wire = baseWire({ execution_policy: UNKNOWN_POLICY, chief_wake_ceiling: 31, turn_budget: 40 });
    const parsed = fromWireProjectProfile(wire, GLOBAL);
    expect(parsed.executionPolicy).toEqual(UNKNOWN_POLICY);
    expect(isUnsupportedExecutionPolicy(parsed.executionPolicy)).toBe(true);
    expect(parsed.chiefWakeCeiling).toBe(31);
    const saved = toWireProjectProfile({ ...parsed, chiefWakeCeiling: 45, turnLimit: 60 }, GLOBAL);
    expect("execution_policy" in saved).toBe(false);
    expect(saved.chief_wake_ceiling).toBe(45);
    expect(saved.turn_budget).toBe(60);
    const unknownMode = { version: 1, mode: "turbo" } as CrewExecutionPolicy;
    expect(isUnsupportedExecutionPolicy(unknownMode)).toBe(true);
    expect(toWireProjectProfile({ ...parsed, executionPolicy: unknownMode }, GLOBAL)).not.toHaveProperty("execution_policy");
  });

  it("marks ceiling overrides and unknown policies as project overrides on reload", () => {
    const defaultWire = baseWire({ turn_budget: 20 });
    expect(fromWireProjectProfile(defaultWire, GLOBAL).useGlobalDefaults).toBe(true);
    const ceilingOnly = fromWireProjectProfile(baseWire({ turn_budget: 20, chief_wake_ceiling: 31 }), GLOBAL);
    expect(ceilingOnly.useGlobalDefaults).toBe(false);
    expect(toWireProjectProfile(ceilingOnly, GLOBAL).execution_policy).toEqual(continuousExecutionPolicy());
    const unknown = fromWireProjectProfile(baseWire({ execution_policy: UNKNOWN_POLICY, chief_wake_ceiling: 20 }), GLOBAL);
    expect(unknown.useGlobalDefaults).toBe(false);
  });

  it("preserves saved values above any UI range and drops invalid zero/negative ceilings", () => {
    const high = fromWireProjectProfile(baseWire({ chief_wake_ceiling: 500 }), GLOBAL);
    expect(high.chiefWakeCeiling).toBe(500);
    expect(toWireProjectProfile(high, GLOBAL).chief_wake_ceiling).toBe(500);
    expect(effectiveChiefWakeCeiling({ chiefWakeCeiling: 500, turnLimit: 20 }, 20)).toBe(500);
    const zero = fromWireProjectProfile(baseWire({ chief_wake_ceiling: 0 }), GLOBAL);
    expect(zero.chiefWakeCeiling).toBeUndefined();
    expect(effectiveChiefWakeCeiling(zero, 20)).toBe(20);
  });

  it("sanitizes local storage: upgrades legacy finite string/object to continuous and drops invalid shapes", () => {
    const clean = sanitizeProjects(
      {
        "p-app": {
          ...buildDefaultProjectProfile("p-app", GLOBAL, "ready"),
          executionPolicy: UNKNOWN_POLICY,
          chiefWakeCeiling: 31,
        },
        "p-legacy": {
          ...buildDefaultProjectProfile("p-legacy", GLOBAL, "ready"),
          executionPolicy: "finite",
        },
        "p-zero": {
          ...buildDefaultProjectProfile("p-zero", GLOBAL, "ready"),
          chiefWakeCeiling: 0,
          executionPolicy: { version: 2 },
        },
      },
      GLOBAL,
      ["npm test"],
      () => "default",
    );
    expect(clean["p-app"]?.executionPolicy).toEqual(UNKNOWN_POLICY);
    expect(clean["p-app"]?.chiefWakeCeiling).toBe(31);
    expect(clean["p-legacy"]?.executionPolicy).toEqual({ version: 1, mode: "continuous" });
    expect(clean["p-zero"]?.chiefWakeCeiling).toBeUndefined();
    expect(clean["p-zero"]?.executionPolicy).toBeUndefined();
  });
});

describe("Crew profile store policy/ceiling persistence", () => {
  it("omits an unsupported policy on save while sending the new ceiling, then keeps the stored unknown policy", async () => {
    const unknown = fromWireProjectProfile(baseWire({ execution_policy: UNKNOWN_POLICY, chief_wake_ceiling: 20, turn_budget: 20 }), GLOBAL);
    useCrewProfiles.setState({ projects: { "p-app": unknown } });
    const captured: WireProjectCrewProfile[] = [];
    vi.spyOn(channel, "putProjectCrewProfile").mockImplementation(async (_projectId, body) => {
      captured.push(body);
      return { ...body, project_id: "p-app", execution_policy: UNKNOWN_POLICY, chief_wake_ceiling: body.chief_wake_ceiling ?? 20 } as WireProjectCrewProfile;
    });
    useCrewProfiles.getState().saveProjectProfile("p-app", { ...unknown, chiefWakeCeiling: 24 });
    await vi.waitFor(() => expect(captured).toHaveLength(1));
    const body = captured[0]!;
    expect("execution_policy" in body).toBe(false);
    expect(body.chief_wake_ceiling).toBe(24);
    await vi.waitFor(() => expect(useCrewProfiles.getState().projects["p-app"]?.chiefWakeCeiling).toBe(24));
    expect(useCrewProfiles.getState().projects["p-app"]?.executionPolicy).toEqual(UNKNOWN_POLICY);
  });
});
