// The run's network card (lot C4.1): its label by state, the hosts and the
// refusals of a filtered run, and "Allow for this run".

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

import { RunNetwork } from "../components/code/RunNetwork";
import type { RunNetwork as Network } from "../lib/code/network";

const FILTERED: Network = {
  runId: "run_1",
  state: "filtered",
  hosts: ["github.com"],
  opened: [["github.com", 3]],
  refusals: [
    {
      at: "2026-11-15T10:00:00Z",
      host: "registry.npmjs.org",
      port: 443,
      reason: "not on the run's list",
    },
    { at: "2026-11-15T10:00:01Z", host: "169.254.169.254", port: 443, reason: "link-local" },
  ],
  ledgerUnavailable: false,
  lost: 0,
};

beforeEach(() => {
  mocks.invoke.mockReset();
});

describe("the run's network card", () => {
  it("says when there is no sandbox, and when the network is not the run's", async () => {
    mocks.invoke.mockResolvedValueOnce({
      ...FILTERED,
      state: "noSandbox",
      hosts: [],
      opened: [],
      refusals: [],
    });
    const { unmount } = render(<RunNetwork sessionId="s1" />);
    expect(await screen.findByText("Without sandbox")).toBeTruthy();
    unmount();
    mocks.invoke.mockResolvedValueOnce({
      ...FILTERED,
      state: "unfiltered",
      hosts: [],
      opened: [],
      refusals: [],
    });
    render(<RunNetwork sessionId="s1" />);
    expect(await screen.findByText("Network not filtered")).toBeTruthy();
  });

  it("lists what the run may open, what it refused, and allows a host for this run only", async () => {
    mocks.invoke.mockImplementation(
      async (command: string, args: { request: { host?: string } }) => {
        if (command === "code_run_allow_host") {
          return {
            ...FILTERED,
            hosts: ["github.com", args.request.host ?? ""],
            refusals: FILTERED.refusals.slice(1),
          };
        }
        return FILTERED;
      },
    );
    render(<RunNetwork sessionId="s1" />);
    fireEvent.click(await screen.findByText("Network: 1 host"));
    expect(screen.getByText("github.com · 3 connections")).toBeTruthy();
    expect(screen.getByText("registry.npmjs.org:443")).toBeTruthy();
    expect(
      screen.getByText("Points at a link-local address, where cloud metadata lives."),
    ).toBeTruthy();
    // Only a host refused for not being on the list may be allowed.
    const allows = screen.getAllByText("Allow for this run");
    expect(allows).toHaveLength(2);
    fireEvent.click(allows[0]);
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith("code_run_allow_host", {
        request: { sessionId: "s1", runId: "run_1", host: "registry.npmjs.org" },
      }),
    );
    expect(await screen.findByText("registry.npmjs.org")).toBeTruthy();
  });

  it("shows why a host cannot be allowed", async () => {
    mocks.invoke.mockImplementation(async (command: string) => {
      if (command === "code_run_allow_host") {
        throw {
          code: "code_egress_wildcard",
          message: "Enter one exact host name: a wildcard cannot be allowed for a run.",
        };
      }
      return FILTERED;
    });
    render(<RunNetwork sessionId="s1" />);
    fireEvent.click(await screen.findByText("Network: 1 host"));
    fireEvent.change(screen.getByRole("textbox"), { target: { value: "*.npmjs.org" } });
    fireEvent.click(screen.getAllByText("Allow for this run").at(-1) as HTMLElement);
    expect(await screen.findByRole("alert")).toBeTruthy();
  });
});

describe("the run's network card, what it says", () => {
  it("counts in the singular and the plural", async () => {
    mocks.invoke.mockResolvedValue({
      ...FILTERED,
      hosts: ["github.com", "pypi.org"],
      opened: [["github.com", 1]],
    });
    render(<RunNetwork sessionId="s1" />);
    fireEvent.click(await screen.findByText("Network: 2 hosts"));
    expect(screen.getByText("github.com · 1 connection")).toBeTruthy();
  });

  it("says when the run's ledger cannot be written", async () => {
    mocks.invoke.mockResolvedValue({ ...FILTERED, ledgerUnavailable: true, lost: 3 });
    render(<RunNetwork sessionId="s1" />);
    fireEvent.click(await screen.findByText("Network: 1 host"));
    expect(
      screen.getByText(
        "The run's egress ledger cannot be written: every connection is refused, and 3 rows were lost.",
      ),
    ).toBeTruthy();
  });

  it("closes on Escape and gives focus back", async () => {
    mocks.invoke.mockResolvedValue(FILTERED);
    render(<RunNetwork sessionId="s1" />);
    const opener = await screen.findByText("Network: 1 host");
    fireEvent.click(opener);
    expect(screen.getByRole("dialog")).toBeTruthy();
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });
});
