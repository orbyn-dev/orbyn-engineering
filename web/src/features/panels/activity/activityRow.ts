import type { ToolAction } from "../../../product/timeline/toolTrace";
import type { PlanStep, TimelineEntry, ToolItem } from "../../../product/timeline/types";
import type { SkillEvidence } from "./skillEvidence";

export interface ActivityRow {
  entry: TimelineEntry;
  tool?: ToolItem;
  runId: string | null;
  action: ToolAction | null;
  failed: boolean;
  label: string;
  steps?: PlanStep[];
  skill?: SkillEvidence;
  receipt?: { status: "Included" | "Prepared" | "Incomplete receipt"; masking: string };
}
