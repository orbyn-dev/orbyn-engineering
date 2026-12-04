import { render, screen, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { AccountCard } from "./AccountCard";
import { ConnectPlanner } from "./ConnectPlanner";
import { PairPhone } from "./PairPhone";
import { PhoneOffline } from "./PhoneOffline";
import { sampleAccount, sampleConsent, samplePairing } from "./sample";
import { UNAVAILABLE_REASON } from "./Unavailable";

const disabled = (...controls: HTMLElement[]) => {
  for (const control of controls) {
    expect(control).toBeDisabled();
    expect(control).toHaveAttribute("title", UNAVAILABLE_REASON);
  }
};

it("account: draws the sign-in card with the sample email, Sign in, Use a passkey and the optional note, all disabled", () => {
  render(<AccountCard account={sampleAccount} />);
  expect(screen.getByRole("heading", { name: "Sign in to Orbyn" })).toBeVisible();
  expect(screen.getByText("One Orbyn account for Engineering, Planner and every Orbyn app.")).toBeVisible();
  const email = screen.getByLabelText("Email");
  expect(email).toHaveValue("sam@example.com");
  const password = screen.getByLabelText("Password");
  expect(password).toHaveAttribute("type", "password");
  disabled(email, password, screen.getByRole("button", { name: "Sign in" }), screen.getByRole("button", { name: "Use a passkey" }));
  expect(screen.getByText("Optional. Engineering works fully without an account.")).toBeVisible();
  expect(screen.getByRole("note")).toHaveTextContent("Sample data. Available with Orbyn accounts.");
});

it("connect-planner: shows the consent rows with Allow, Asked separately and Never, the lists it can use, Cancel and Connect", () => {
  render(<ConnectPlanner consent={sampleConsent} />);
  expect(screen.getAllByRole("heading", { name: "Connect Orbyn Planner" }).length).toBeGreaterThan(0);
  expect(screen.getByText(/It joins as a limited device and sees only the lists you pick\./)).toBeVisible();
  const row = (label: string) => screen.getByText(label).closest("div")!;
  expect(row("Create tasks in your lists")).toHaveTextContent("Allow");
  expect(row("See your calendar's busy times")).toHaveTextContent("Allow");
  expect(row("Link threads and pull requests to tasks")).toHaveTextContent("Allow");
  expect(row("Update the tasks it created")).toHaveTextContent("Allow");
  expect(row("Update any task")).toHaveTextContent("Asked separately");
  expect(row("Delete tasks")).toHaveTextContent("Never");
  const lists = screen.getByRole("group", { name: "Lists it can use" });
  const boxes = within(lists).getAllByRole("checkbox");
  expect(boxes.map((box) => (box as HTMLInputElement).checked)).toEqual([true, true, false, false]);
  expect(lists).toHaveTextContent("Orbyn launchBugsHomeShopping");
  disabled(...boxes, screen.getByRole("button", { name: "Cancel" }), screen.getByRole("button", { name: "Connect" }));
  expect(screen.getByText(/You can see its activity or disconnect it in Planner, Settings, Connected apps\./)).toBeVisible();
});

it("pair-phone: shows the sample code, the same six digits to confirm, They match, and the paired device with Remove", () => {
  render(<PairPhone offer={samplePairing} />);
  expect(screen.getByRole("heading", { name: "Remote access" })).toBeVisible();
  expect(screen.getByRole("heading", { name: "Pair a phone" })).toBeVisible();
  expect(screen.getByText("Open Orbyn on your phone and scan this code.")).toBeVisible();
  expect(screen.getByText("Then check that both screens show")).toBeVisible();
  expect(screen.getByRole("img", { name: "Sample pairing code, not scannable" })).toBeVisible();
  expect(screen.getByLabelText("Pairing digits 418 093")).toHaveTextContent("418 093");
  disabled(screen.getByRole("button", { name: "Cancel" }), screen.getByRole("button", { name: "They match" }), screen.getByRole("button", { name: "Remove" }));
  expect(screen.getByRole("heading", { name: "Paired devices" })).toBeVisible();
  const device = screen.getByText("Sam's iPhone").closest("li")!;
  expect(device).toHaveTextContent("iOS 18 · Trusted since today");
  expect(screen.getByRole("list", { name: "Settings sections (sample)" }).querySelector("[aria-current=page]")).toHaveTextContent("Remote access");
});

it("conn-remote: names the offline MacBook Pro on the thread list and the thread, with the reply queued for it", () => {
  render(<PhoneOffline />);
  const list = screen.getByRole("region", { name: "Threads on a phone, machine offline" });
  expect(within(list).getByRole("heading", { name: "Threads" })).toBeVisible();
  expect(within(list).getByRole("status")).toHaveTextContent("MacBook Pro is offline. Threads resume when it’s back.");
  expect(list).toHaveTextContent("Fix login redirectpausedProject icon picker2hUsage cost filters1d");
  const thread = screen.getByRole("region", { name: "A thread on a phone, machine offline" });
  expect(within(thread).getByRole("heading", { name: "Fix login redirect" })).toBeVisible();
  expect(thread).toHaveTextContent("MacBook Pro is offline");
  expect(thread).toHaveTextContent("The redirect ignores the next parameter, so everyone lands on /home.");
  const reply = within(thread).getByRole("textbox", { name: "Reply" });
  expect(reply).toHaveAttribute("placeholder", "Message queued for MacBook Pro");
  disabled(reply);
});
