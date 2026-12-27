import { expect, it } from "vitest";
import { createAccountMock } from "../account";

const email = "dev@example.com";

it.each([
  { choice: "default", body: {}, waiting: 3 },
  { choice: "keep", body: { discard_unsynced: false }, waiting: 3 },
  { choice: "discard", body: { discard_unsynced: true }, waiting: 0 },
])("applies the sign-out choice to pending settings on the next sign-in: $choice", ({ body, waiting }) => {
  const account = createAccountMock();
  account.reset(true, email);
  account.setWaiting(3);
  expect(account.handle("POST", "/api/account/sign-out", body).status).toBe(204);
  expect(account.handle("GET", "/api/account", null).body).toMatchObject({ sync: { kind: "signed_out" } });

  // A repeated sign-out with no active session must not discard changes already kept.
  expect(account.handle("POST", "/api/account/sign-out", { discard_unsynced: true }).status).toBe(204);
  expect(account.handle("POST", "/api/account/sign-in", { email, password: "correct horse battery" }).status).toBe(200);
  expect(account.handle("GET", "/api/account", null).body).toMatchObject({
    session: { email }, sync: { kind: "online", waiting },
  });
});
