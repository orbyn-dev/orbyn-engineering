import { expect, test } from "@playwright/test";
import { isAzureWiqlRead } from "./azureRequests";

test("Azure write checks exclude only the project's WIQL search POST", () => {
  const path = "/acme/Orbyn/_apis/wit/wiql";
  const other = [
    { method: "PATCH", path },
    { method: "POST", path: "/acme/Other/_apis/wit/wiql" },
    { method: "POST", path: "/acme/Orbyn/unexpected/wiql" },
    { method: "POST", path: "/acme/Orbyn/_apis/wit/workitems/$Issue" },
  ];
  const requests = [{ method: "POST", path }, ...other];
  expect(requests.filter((request) => !isAzureWiqlRead("acme/Orbyn", request))).toEqual(other);
});
