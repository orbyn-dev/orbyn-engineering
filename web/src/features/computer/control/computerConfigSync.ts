import type { ComputerUseConfig } from "../../../api/types";

export type ComputerConfigSyncEvent =
  | { kind: "stop_started"; gen: number }
  | { kind: "config_committed"; gen: number; config: ComputerUseConfig; source: "control" | "plugins" };

type Listener = (event: ComputerConfigSyncEvent) => void;
let configGen = 0;
let latestStopGen = 0;
const listeners = new Set<Listener>();

const emit = (event: ComputerConfigSyncEvent) => { for (const fn of [...listeners]) fn(event); };
export const getComputerConfigGen = (): number => configGen;
export const beginComputerConfigWrite = (): number => ++configGen;
export const beginComputerStop = (): number => {
  configGen += 1;
  latestStopGen = configGen;
  emit({ kind: "stop_started", gen: configGen });
  return configGen;
};
export const isComputerConfigWriteCurrent = (gen: number): boolean => gen === configGen && gen >= latestStopGen;
export const commitComputerConfig = (config: ComputerUseConfig, gen: number, source: "control" | "plugins"): boolean => {
  if (!isComputerConfigWriteCurrent(gen)) return false;
  emit({ kind: "config_committed", gen, config, source });
  return true;
};
export const subscribeComputerConfigSync = (listener: Listener): (() => void) => {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
};
export const resetComputerConfigSync = (): void => { configGen += 1; latestStopGen = 0; };
