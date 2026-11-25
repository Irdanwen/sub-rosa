// "Share the run" in the run bar (lot C8.8, ADR-0143): the button beside
// the provenance line, the dialog that asks Rust for the bundle (Rust picks
// where to write it), the key shown once, and nothing written when the
// person closes the save dialog.

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

import { RunProvenance } from "../components/code/RunProvenance";

const PROVENANCE = {
  runId: "run_1",
  state: "verified",
  code: null,
  lines: 12,
  checkpoints: 2,
  completions: 3,
  receiptsAbsent: true,
  commit: null,
};

beforeEach(() => {
  mocks.invoke.mockReset();
});

function answer(shared: unknown) {
  mocks.invoke.mockImplementation(async (command: string) =>
    command === "code_run_provenance" ? PROVENANCE : shared,
  );
}

describe("sharing a run", () => {
  it("asks Rust for the bundle and shows its key once, with the signer", async () => {
    answer({
      cancelled: false,
      fileName: "run_1.subrosa-bundle",
      key: "k".repeat(43),
      bundle: "b".repeat(32),
      completions: 4,
      turns: 1,
      withheld: [".env"],
      signer: "PUBLICKEY=",
      fingerprint: "f".repeat(64),
    });
    render(<RunProvenance sessionId="s1" />);
    fireEvent.click(await screen.findByText("Share the run"));
    expect(screen.getByRole("dialog")).toBeTruthy();
    fireEvent.click(screen.getByText("Choose where to save it"));
    await screen.findByText("k".repeat(43));
    // The request names the run, never a place to write.
    expect(mocks.invoke).toHaveBeenCalledWith("code_bundle_share", { request: { runId: "run_1" } });
    expect(screen.getByText(/Saved as run_1.subrosa-bundle/)).toBeTruthy();
    expect(screen.getByText(/PUBLICKEY=/)).toBeTruthy();
    expect(screen.getByText(/\.env/)).toBeTruthy();
  });

  it("lists what was held back as not text, and says what cannot be detected (third pass)", async () => {
    answer({
      cancelled: false,
      fileName: "run_1.subrosa-bundle",
      key: "k".repeat(43),
      bundle: "b".repeat(32),
      completions: 4,
      turns: 1,
      withheld: [],
      notText: ["img.png", "value.gz"],
      carried: 3,
      signer: "PUBLICKEY=",
      fingerprint: "f".repeat(64),
    });
    render(<RunProvenance sessionId="s1" />);
    fireEvent.click(await screen.findByText("Share the run"));
    expect(screen.getByText(/only on a Mac, inside a jail: on Windows/)).toBeTruthy();
    fireEvent.click(screen.getByText("Choose where to save it"));
    await screen.findByText("k".repeat(43));
    expect(screen.getByText(/not text: img\.png, value\.gz/)).toBeTruthy();
    expect(screen.getByText(/3 files leave in the bundle/)).toBeTruthy();
    expect(screen.getByText(/cannot be detected/)).toBeTruthy();
  });

  it("shows nothing when the save dialog was closed, and says a refusal", async () => {
    answer({ cancelled: true, completions: 0, turns: 0, withheld: [] });
    render(<RunProvenance sessionId="s1" />);
    fireEvent.click(await screen.findByText("Share the run"));
    fireEvent.click(screen.getByText("Choose where to save it"));
    await waitFor(() => expect(screen.getByText("Choose where to save it")).toBeTruthy());
    expect(screen.queryByText("Copy the key")).toBeNull();
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "code_run_provenance") return PROVENANCE;
      throw {
        code: "code_bundle_engine",
        message: "Only a run of Sub Rosa's own agent can be shared.",
      };
    });
    fireEvent.click(screen.getByText("Choose where to save it"));
    expect((await screen.findByRole("alert")).textContent).toContain("Only a run");
  });
});
