// What the home's mosaic opens (ADR-0170): a template copied once in Apps,
// even under React's development double run, and Compose on the recipe
// chosen, waiting for the image.

import { act, render, screen, waitFor } from "@testing-library/react";
import { StrictMode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const state = vi.hoisted(() => ({ invoke: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: state.invoke,
  convertFileSrc: (path: string) => path,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => {}) }));

beforeEach(() => {
  // The first case stands the desks in; the others mount the real ones.
  vi.doUnmock("../components/studio/useMediaCatalog");
  vi.doUnmock("../components/studio/WorkflowStudio");
  vi.doUnmock("../components/studio/compose/ComposeStudio");
  vi.resetModules();
  window.localStorage.clear();
  state.invoke.mockReset().mockImplementation(async () => []);
});

describe("the mosaic's cards", () => {
  it("send a template to Apps and a recipe to Compose", async () => {
    vi.doMock("../components/studio/useMediaCatalog", () => ({
      useMediaCatalog: () => ({
        catalog: { backend: "carpe-diem", models: [] },
        loading: false,
        error: undefined,
        retry: vi.fn(),
      }),
    }));
    vi.doMock("../components/studio/WorkflowStudio", () => ({
      WorkflowStudio: ({ pendingTemplateId }: { pendingTemplateId?: string }) => (
        <p>{pendingTemplateId ? `copying ${pendingTemplateId}` : "workflows tab"}</p>
      ),
    }));
    vi.doMock("../components/studio/compose/ComposeStudio", () => ({
      ComposeStudio: ({ pendingRecipeId }: { pendingRecipeId?: string }) => (
        <p>{pendingRecipeId ? `composing with ${pendingRecipeId}` : "compose tool"}</p>
      ),
    }));
    const { StudioView } = await import("../components/studio/StudioView");
    render(<StudioView />);
    const template = (await import("../lib/studio/workflow/templates")).templateWorkflows()[0];
    act(() => screen.getByRole("button", { name: template.name }).click());
    expect(await screen.findByText(`copying ${template.id}`)).toBeInTheDocument();

    act(() => screen.getByRole("button", { name: "Home" }).click());
    act(() => screen.getByRole("button", { name: "Expressions" }).click());
    expect(await screen.findByText("composing with expressions")).toBeInTheDocument();
  });

  it("copies a template once, even when the effect runs twice", async () => {
    state.invoke.mockImplementation(async (command: string) => {
      if (command === "studio_workflow_list") return [];
      if (command === "workflow_run_history" || command === "workflow_run_list") return [];
      if (command === "workflow_cache_known") return [];
      return null;
    });
    const { WorkflowStudio } = await import("../components/studio/WorkflowStudio");
    const { listWorkflows } = await import("../lib/studio/workflow/store");
    const { templateWorkflows } = await import("../lib/studio/workflow/templates");
    const template = templateWorkflows()[0];
    const applied = vi.fn();
    render(
      <StrictMode>
        <WorkflowStudio
          catalog={{ backend: "carpe-diem", models: [] }}
          pendingTemplateId={template.id}
          onPendingTemplateApplied={applied}
        />
      </StrictMode>,
    );
    await waitFor(() => expect(applied).toHaveBeenCalled());
    const copies = listWorkflows().filter(
      (workflow) => (workflow.extra as { template?: string } | undefined)?.template === template.id,
    );
    expect(copies).toHaveLength(1);
  });

  it("open Compose on the recipe, after the image is picked", async () => {
    const { ComposeStudio } = await import("../components/studio/compose/ComposeStudio");
    const applied = vi.fn();
    render(
      <ComposeStudio
        catalog={{ backend: "carpe-diem", models: [] }}
        pendingRecipeId="light"
        onPendingRecipeApplied={applied}
      />,
    );
    expect(
      await screen.findByText(
        "Pick the image to start from. The Light and seasons recipe is ready for it.",
      ),
    ).toBeInTheDocument();
    expect(applied).toHaveBeenCalledTimes(1);
  });
});
