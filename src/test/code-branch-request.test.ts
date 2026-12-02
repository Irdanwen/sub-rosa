// What the window sends to `code_meeting_branched` (X2, pass 4): the check
// before a branch SAYS it is a check, and a recording names its branch. A
// recording whose branch was lost is never sent, because the app would not
// take it for a recording.
import { beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (command: string, args?: unknown) => invokeMock(command, args),
  convertFileSrc: (path: string) => path,
}));

import { meetingBranchAllowed, meetingBranched } from "../lib/code/meeting-task";

describe("the two calls of code_meeting_branched", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValue(undefined);
  });

  it("says the check is a check", async () => {
    await meetingBranchAllowed("source-1");
    expect(invokeMock).toHaveBeenCalledWith("code_meeting_branched", {
      request: { sourceSessionId: "source-1", checkOnly: true },
    });
  });

  it("records a branch by its id, and never says it is a check", async () => {
    await meetingBranched("source-1", "branch-1");
    expect(invokeMock).toHaveBeenCalledWith("code_meeting_branched", {
      request: { sourceSessionId: "source-1", branchSessionId: "branch-1" },
    });
  });

  it("never sends a recording that lost its branch", async () => {
    for (const lost of ["", undefined as unknown as string]) {
      await expect(meetingBranched("source-1", lost)).rejects.toThrow();
    }
    expect(invokeMock).not.toHaveBeenCalled();
  });
});
