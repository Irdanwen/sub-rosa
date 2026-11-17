import { describe, expect, it } from "vitest";
import { requestAnsweredOnPhone } from "../lib/code/phone-approval";

describe("an approval answered from the phone (lot C6.2)", () => {
  it("names the request only for the plugin's own frame", () => {
    const id = "6f1d2c3b-4a59-4e6f-8a7b-9c0d1e2f3a4b";
    expect(
      requestAnsweredOnPhone({
        type: "approval.response",
        payload: { request_id: id, choice: "once", answered_on: "phone" },
      }),
    ).toBe(id);
    // The desk's own reply, synthesized by the window, is not the phone's.
    expect(
      requestAnsweredOnPhone({
        type: "approval.response",
        payload: { request_id: id, choice: "once" },
      }),
    ).toBeNull();
    expect(
      requestAnsweredOnPhone({ type: "approval.request", payload: { answered_on: "phone" } }),
    ).toBeNull();
    expect(
      requestAnsweredOnPhone({
        type: "approval.response",
        payload: { request_id: 7, answered_on: "phone" },
      }),
    ).toBeNull();
  });
});
