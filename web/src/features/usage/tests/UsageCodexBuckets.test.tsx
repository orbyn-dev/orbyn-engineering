import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { codexWindow, engine, limitsOf } from "../support/fakeUsageServer";
import { LimitsAsking, LimitsView } from "../UsageLimits";

it("renders main Codex windows directly and groups rateLimitsByLimitId buckets under subheadings", () => {
  const future = new Date(Date.now() + 2 * 3600_000).toISOString();
  const data = limitsOf([
    {
      engine: "codex",
      checked_at: "",
      limits: {},
      plan: "Plus",
      windows: [
        codexWindow({ id: "primary", label: "5 hours", used_percent: 25, window_minutes: 300, resets_at: future }),
        codexWindow({ id: "secondary", label: "7 days", used_percent: 40, window_minutes: 10080, resets_at: future }),
        codexWindow({ id: "individual", label: "Monthly credit limit", used_percent: 10, window_minutes: null, resets_at: future }),
        codexWindow({ id: "codex_spark:primary", label: "Spark · 5 hours", used_percent: 55, window_minutes: 300, resets_at: future }),
        codexWindow({ id: "codex_spark:secondary", label: "Spark · 7 days", used_percent: 70, window_minutes: 10080, resets_at: future }),
        codexWindow({ id: "gpt-6.3-astra:primary", label: "GPT-6.3 Astra · 5 hours", used_percent: 82, window_minutes: 300, resets_at: future }),
        codexWindow({ id: "gpt-6.3-astra:individual", label: "GPT-6.3 Astra · Monthly credit limit", used_percent: 15, window_minutes: null, resets_at: future }),
      ],
    },
  ]);

  const { container } = render(
    <LimitsView
      data={data}
      nameOf={(id) => (id === "codex" ? "Codex" : id)}
      engines={[engine("codex", "Codex")]}
    />,
  );

  const codexSection = screen.getByRole("region", { name: "Codex · Plus" });
  expect(within(codexSection).getByRole("heading", { level: 2, name: "Codex · Plus" })).toBeVisible();

  // Main windows stay directly under the main Codex section, outside .limit-bucket.
  const directRows = [...codexSection.querySelectorAll(":scope > .limit-win")];
  expect(directRows.map((row) => row.getAttribute("aria-label"))).toEqual([
    "5-hour window",
    "Weekly limit",
    "Monthly credit limit",
  ]);

  // Split buckets sit inside .limit-bucket subsections with h3 headings.
  const buckets = [...container.querySelectorAll(".limit-bucket")];
  expect(buckets).toHaveLength(2);

  const sparkBucket = buckets[0] as HTMLElement;
  expect(within(sparkBucket).getByRole("heading", { level: 3, name: "Spark" })).toBeVisible();
  expect(within(sparkBucket).getByRole("group", { name: "5-hour window" })).toHaveTextContent("55% used");
  expect(within(sparkBucket).getByRole("group", { name: "Weekly limit" })).toHaveTextContent("70% used");

  const astraBucket = buckets[1] as HTMLElement;
  expect(within(astraBucket).getByRole("heading", { level: 3, name: "GPT-6.3 Astra" })).toBeVisible();
  expect(within(astraBucket).getByRole("group", { name: "5-hour window" })).toHaveTextContent("82% used");
  expect(within(astraBucket).getByRole("group", { name: "Monthly credit limit" })).toHaveTextContent("15% used");
});

it("falls back to limit_id when a bucket window label lacks the separator", () => {
  const data = limitsOf([
    {
      engine: "codex",
      checked_at: "",
      limits: {},
      plan: null,
      windows: [
        codexWindow({ id: "custom_bucket:primary", label: "5 hours", used_percent: 33, window_minutes: 300 }),
      ],
    },
  ]);

  const { container } = render(<LimitsView data={data} nameOf={(id) => (id === "codex" ? "Codex" : id)} />);
  const bucket = container.querySelector(".limit-bucket") as HTMLElement;
  expect(bucket).not.toBeNull();
  expect(within(bucket).getByRole("heading", { level: 3, name: "custom_bucket" })).toBeVisible();
  expect(within(bucket).getByRole("group", { name: "5-hour window" })).toHaveTextContent("33% used");
});

it("renders separate Codex account instances without placing them in unsupported rows", async () => {
  const user = userEvent.setup();
  const onRetry = vi.fn();
  const engines = [
    engine("codex", "Codex"),
    engine("codex-work", "Codex · Work", { instance_of: "codex" }),
    engine("codex-personal", "Codex · Personal", { instance_of: "codex" }),
    engine("opencode", "OpenCode"),
  ];
  const data = limitsOf(
    [
      {
        engine: "codex",
        checked_at: "",
        limits: {},
        plan: "Plus",
        windows: [codexWindow({ id: "primary", label: "5 hours", used_percent: 20, window_minutes: 300 })],
      },
      {
        engine: "codex-work",
        checked_at: "",
        limits: {},
        plan: "Pro",
        windows: [
          codexWindow({ id: "primary", label: "5 hours", used_percent: 64, window_minutes: 300 }),
          codexWindow({ id: "codex_spark:primary", label: "Spark · 5 hours", used_percent: 12, window_minutes: 300 }),
        ],
      },
    ],
    [{ engine: "codex-personal", reason: "Session expired" }],
  );

  const nameOf = (id: string) => engines.find((item) => item.id === id)?.name ?? id;

  render(<LimitsView data={data} nameOf={nameOf} engines={engines} onRetry={onRetry} />);

  const primarySection = screen.getByRole("region", { name: "Codex · Plus" });
  expect(within(primarySection).getByRole("group", { name: "5-hour window" })).toHaveTextContent("20% used");

  const workSection = screen.getByRole("region", { name: "Codex · Work · Pro" });
  expect(within(workSection).getByRole("heading", { level: 3, name: "Spark" })).toBeVisible();
  expect(within(workSection).getAllByRole("group", { name: "5-hour window" })).toHaveLength(2);

  // Failed instance appears under "Reported by each engine" with retry, never "No supported route yet".
  const reported = screen.getByRole("region", { name: "Reported by each engine" });
  expect(within(reported).getByText("Codex · Personal")).toBeVisible();
  expect(within(reported).queryByText("Codex · Work")).toBeNull();
  expect(within(reported).queryByText("OpenCode")).toBeNull();

  // Unsupported engines collapse inside "Other providers".
  const other = screen.getByText("Other providers").closest("details")!;
  expect(other).not.toHaveAttribute("open");
  expect(within(other).getByText("1 not reported")).toBeVisible();
  await user.click(within(other).getByText("Other providers"));
  expect(within(other).getByText("OpenCode")).toBeVisible();

  await user.click(within(reported).getByRole("button", { name: "Try again for Codex · Personal" }));
  expect(onRetry).toHaveBeenCalledWith("codex-personal");
});

it("renders LimitsAsking placeholders for Codex and its installed instances", () => {
  const engines = [
    engine("codex", "Codex"),
    engine("codex-work", "Codex · Work", { instance_of: "codex" }),
  ];
  const nameOf = (id: string) => engines.find((item) => item.id === id)?.name ?? id;

  render(<LimitsAsking nameOf={nameOf} engines={engines} />);

  expect(screen.getByText("Asking Codex…")).toBeVisible();
  expect(screen.getByText("Asking Codex · Work…")).toBeVisible();
});
