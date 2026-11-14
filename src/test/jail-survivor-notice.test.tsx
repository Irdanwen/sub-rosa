import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { JailSurvivorNotice } from "../components/agent/JailSurvivorNotice";

const mocks = vi.hoisted(() => ({
  pending: vi.fn(),
  dismiss: vi.fn(),
  listeners: new Map<string, () => void>(),
}));

vi.mock("../lib/jail-notice", () => ({
  JAIL_SURVIVOR_EVENT: "subrosa://jail-survivor",
  jailSurvivorNotice: mocks.pending,
  dismissJailSurvivorNotice: mocks.dismiss,
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (event: string, handler: () => void) => {
    mocks.listeners.set(event, handler);
    return () => mocks.listeners.delete(event);
  }),
}));

describe("JailSurvivorNotice", () => {
  beforeEach(() => {
    mocks.pending.mockReset();
    mocks.dismiss.mockReset();
    mocks.listeners.clear();
  });

  it("says a sandboxed process could not be stopped, and is gone once read", async () => {
    mocks.pending.mockResolvedValue(true);
    mocks.dismiss.mockResolvedValue(undefined);
    render(<JailSurvivorNotice />);
    expect(await screen.findByText(/could not be stopped/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Got it" }));
    await waitFor(() => expect(mocks.dismiss).toHaveBeenCalled());
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("shows when a sweep fails while the window is open", async () => {
    mocks.pending.mockResolvedValue(false);
    render(<JailSurvivorNotice />);
    await waitFor(() => expect(mocks.listeners.has("subrosa://jail-survivor")).toBe(true));
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    await act(async () => mocks.listeners.get("subrosa://jail-survivor")?.());
    expect(await screen.findByText(/could not be stopped/)).toBeInTheDocument();
  });
});
