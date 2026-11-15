// A folder's command form (lot C3.3) and what a delegated agent spent.

import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));

import { SubagentCost } from "../components/agent/SubagentCost";
import { ProjectCommandForm } from "../components/code/ProjectCommandForm";
import { forgetTextPricing } from "../lib/carpe-diem-text-pricing";
import type { ProjectCommand } from "../lib/code/project-commands";

const DEPLOY: ProjectCommand = {
  name: "deploy",
  description: "Deploys the app",
  source: ".claude/commands/deploy.md",
  subtask: false,
  runs: [],
  params: [
    { key: "target", inputType: "select", required: true, options: ["staging", "prod"] },
    { key: "count", inputType: "number", required: false, default: "1" },
  ],
};

beforeEach(() => {
  mocks.invoke.mockReset();
  forgetTextPricing();
});

describe("project command form", () => {
  it("refuses a missing field, then sends the values", () => {
    const done = vi.fn();
    render(
      <ProjectCommandForm command={DEPLOY} initial={{ target: "", count: "1" }} onDone={done} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(done).not.toHaveBeenCalled();
    expect(screen.getByText("Fill in this field.")).toBeTruthy();
    fireEvent.change(screen.getByLabelText("target"), { target: { value: "prod" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    expect(done).toHaveBeenCalledWith({ target: "prod", count: "1" });
  });

  it("cancels without values", () => {
    const done = vi.fn();
    render(
      <ProjectCommandForm command={DEPLOY} initial={{ target: "", count: "1" }} onDone={done} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(done).toHaveBeenCalledWith(null);
  });
});

describe("subagent cost", () => {
  it("shows the tokens, and their cost when the model has a price", async () => {
    mocks.invoke.mockResolvedValue([{ model: "m", inputUsdPerMtok: 1, outputUsdPerMtok: 2 }]);
    render(<SubagentCost usage={{ inputTokens: 1000, outputTokens: 500, model: "m" }} />);
    await waitFor(() => expect(screen.getByText(/about \$0\.0020/)).toBeTruthy());
  });

  it("says only the tokens for a model without a price", async () => {
    mocks.invoke.mockResolvedValue([]);
    render(<SubagentCost usage={{ inputTokens: 10, outputTokens: 5, model: "x" }} />);
    await waitFor(() => expect(screen.getByText(/15 tokens/)).toBeTruthy());
    expect(screen.queryByText(/about/)).toBeNull();
  });
});
