/**
 * Renders in flight, shown where their result will land: a cell in the media
 * strip of the project that queued them, under its kind, and a section at the
 * top of the gallery. Read off the durable rows, never written to the gallery
 * (ADR-0020), and never for a row another surface owns (a retouch files its
 * own versions).
 */

import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { StudioMediaScreen } from "../components/mobile/screens/studio/StudioMediaScreen";
import { StudioProjectScreen } from "../components/mobile/screens/studio/StudioProjectScreen";
import { newProject } from "../lib/studio/projects";

const nav = { push: () => {}, replace: () => {}, back: () => {} };
import { seedanceCatalog } from "./fixtures/seedance-catalog";

const tauri = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
const studio = vi.hoisted(() => ({ catalog: vi.fn(), artifacts: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText: vi.fn() }));
vi.mock("../lib/studio/catalog", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/catalog")>()),
  fetchMediaCatalog: studio.catalog,
}));
vi.mock("../lib/studio/artifacts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/artifacts")>()),
  listArtifacts: studio.artifacts,
}));
vi.mock("../lib/carpe-diem-credits", () => ({ useCarpeDiemCredits: () => null }));
vi.mock("../lib/studio/client", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/client")>()),
  mediaJson: vi.fn().mockRejectedValue(new Error("offline")),
  mediaGet: vi.fn().mockRejectedValue(new Error("offline")),
}));

function row(id: string, kind: string, source?: string, projectId?: string) {
  return {
    id,
    kind,
    projectId,
    model: "seedance-2-5-text-to-video-basic",
    prompt: "a harbour",
    extension: kind === "video" ? "mp4" : "png",
    status: "processing",
    source,
    createdAt: new Date(Date.now() - 30_000).toISOString(),
    updatedAt: new Date().toISOString(),
  };
}

beforeEach(() => {
  tauri.invoke.mockReset().mockResolvedValue(undefined);
  tauri.listen.mockReset().mockResolvedValue(() => undefined);
  studio.catalog.mockReset().mockResolvedValue(seedanceCatalog());
  studio.artifacts.mockReset().mockResolvedValue([]);
  window.localStorage.clear();
});

/** The native side: project "p1", and the rows given. */
function native(rows: unknown[]) {
  tauri.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === "media_job_list") return rows;
    if (command === "studio_project_get" && args?.id === "p1")
      return {
        id: "p1",
        name: "Night train",
        archived: false,
        revision: 1,
        updatedAt: new Date().toISOString(),
        document: newProject("Night train").document,
      };
    return undefined;
  });
}

describe("renders in flight", () => {
  it("take their cell in their project's strip under their kind, and a section in the gallery", async () => {
    native([
      row("v1", "video", undefined, "p1"),
      row("r1", "image", "retouch:root", "p1"),
      row("x1", "video", undefined, "p2"),
    ]);
    const project = render(<StudioProjectScreen projectId="p1" mode="image" nav={nav} />);
    // The image strip has nothing of its own: the retouch row is the
    // retouch's, and the video row belongs under Video.
    await screen.findByRole("button", { name: /^Image model/ });
    await waitFor(() => expect(tauri.invoke).toHaveBeenCalledWith("media_job_list"));
    expect(screen.queryByRole("region", { name: "Media" })).toBeNull();

    await userEvent.click(screen.getByRole("tab", { name: "Video" }));
    const strip = await screen.findByRole("region", { name: "Media" });
    // Only this project's: p2's clip is not here.
    expect(strip.querySelectorAll(".mobile-studio-cell-pending")).toHaveLength(1);
    project.unmount();

    render(<StudioMediaScreen nav={nav} />);
    const section = await screen.findByRole("region", { name: "In progress" });
    // The gallery shows every render the Studio queued by hand, not the retouch's.
    expect(section.querySelectorAll(".stage-pending")).toHaveLength(2);
    expect(within(section).getAllByText("Rendering").length).toBe(2);
  });

  it("show nothing when nothing is running", async () => {
    native([]);
    render(<StudioMediaScreen nav={nav} />);
    expect(await screen.findByText("Nothing generated yet")).toBeTruthy();
    expect(screen.queryByRole("region", { name: "In progress" })).toBeNull();
  });

  it("count a heavy image once: its queue row is the one cell", async () => {
    // The row the queue path writes for a heavy image model, owned by the
    // Studio and named to the project; the panel counts no render of its own
    // for a heavy model.
    native([row("i1", "image", "studio", "p1")]);
    render(<StudioProjectScreen projectId="p1" mode="image" nav={nav} />);
    await screen.findByRole("button", { name: /^Image model/ });
    const strip = await screen.findByRole("region", { name: "Media" });
    expect(strip.querySelectorAll(".mobile-studio-cell-pending")).toHaveLength(1);
  });
});
