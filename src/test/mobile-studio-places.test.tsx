/**
 * The Studio on the phone (ADR-0170): the home is the tab's root and the
 * places stack on it; a render made in a project's screen is filed into the
 * project, synchronous or queued; a project's media is its own grid, with the
 * creation views, imports filed into the project and live tiles; a render
 * that lands fades in and chimes once; the timeline is said, never drawn as a
 * control.
 */

import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { StudioNav } from "../app/mobile/nav";
import { StudioScreen } from "../components/mobile/screens/StudioScreen";
import { StudioGallery } from "../components/mobile/screens/studio/StudioGallery";
import { StudioMediaScreen } from "../components/mobile/screens/studio/StudioMediaScreen";
import { StudioProjectScreen } from "../components/mobile/screens/studio/StudioProjectScreen";
import {
  phoneHomeEntries,
  routeOfEntry,
  routeOfPlace,
} from "../components/mobile/screens/studio/places";
import { homeEntries } from "../components/studio/home/home-entries";
import { newProject } from "../lib/studio/projects";
import type { StudioArtifact } from "../lib/studio/types";
import { templateWorkflows } from "../lib/studio/workflow/templates";
import { seedanceCatalog } from "./fixtures/seedance-catalog";

const tauri = vi.hoisted(() => ({ invoke: vi.fn(), listen: vi.fn() }));
const studio = vi.hoisted(() => ({
  catalog: vi.fn(),
  artifacts: vi.fn(),
  generate: vi.fn(),
  save: vi.fn(),
  importFile: vi.fn(),
  frame: vi.fn(),
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: tauri.invoke,
  convertFileSrc: (path: string) => path,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText: vi.fn() }));
vi.mock("../lib/studio/catalog", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/catalog")>()),
  fetchMediaCatalog: studio.catalog,
}));
vi.mock("../lib/studio/artifacts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/artifacts")>()),
  listArtifacts: studio.artifacts,
  saveArtifactFromBase64: studio.save,
}));
vi.mock("../lib/studio/generate-image", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/generate-image")>()),
  generateImages: studio.generate,
}));
vi.mock("../lib/studio/import-asset", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/import-asset")>()),
  importAssetFile: studio.importFile,
}));
vi.mock("../lib/studio/frames", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/frames")>()),
  extractHandoffFrame: studio.frame,
}));
vi.mock("../lib/artifact-media", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/artifact-media")>()),
  artifactDataUrl: vi.fn().mockResolvedValue("blob:clip"),
}));
vi.mock("../lib/carpe-diem-credits", () => ({ useCarpeDiemCredits: () => null }));
vi.mock("../lib/studio/client", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/client")>()),
  mediaJson: vi.fn().mockRejectedValue(new Error("offline")),
  mediaGet: vi.fn().mockRejectedValue(new Error("offline")),
}));

const PNG =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

function catalog() {
  return {
    backend: "carpe-diem" as const,
    priceMultiplier: 1,
    models: [{ id: "chroma", name: "Chroma", mediaType: "image" as const, offline: false }],
  };
}

function file(id: string, extra: Partial<StudioArtifact> = {}): StudioArtifact {
  return {
    id,
    kind: "image",
    path: `/gallery/${id}`,
    fileName: id,
    model: "chroma",
    prompt: `prompt ${id}`,
    createdAt: Date.now() - 3_600_000,
    projectIds: [],
    ...extra,
  } as StudioArtifact;
}

function fakeNav() {
  return {
    push: vi.fn<StudioNav["push"]>(),
    replace: vi.fn<StudioNav["replace"]>(),
    back: vi.fn<StudioNav["back"]>(),
  };
}

/** The native side: one project "p1", files organised on demand. */
let organized: Array<{ id: string; projectIds: string[] }> = [];
let savedProjects = 0;
function nativeSide(rows: unknown[] = []) {
  tauri.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    switch (command) {
      case "studio_project_get":
        return args?.id === "p1"
          ? {
              id: "p1",
              name: "Night train",
              archived: false,
              revision: 1,
              updatedAt: new Date().toISOString(),
              document: newProject("Night train").document,
            }
          : null;
      case "studio_project_list":
        return [];
      case "studio_project_save": {
        savedProjects += 1;
        return {
          id: "made",
          name: "Untitled project",
          archived: false,
          revision: 1,
          updatedAt: new Date().toISOString(),
          document: newProject("Untitled project").document,
        };
      }
      case "studio_artifact_list":
        return [];
      case "studio_artifact_organize": {
        const request = args?.request as { id: string; projectIds: string[] };
        organized.push({ id: request.id, projectIds: request.projectIds });
        return request;
      }
      case "studio_library_list":
        return { collections: [], marks: [] };
      case "media_job_list":
        return rows;
      default:
        return undefined;
    }
  });
}

beforeEach(() => {
  organized = [];
  savedProjects = 0;
  tauri.invoke.mockReset();
  nativeSide();
  tauri.listen.mockReset().mockResolvedValue(() => undefined);
  studio.catalog.mockReset().mockResolvedValue(catalog());
  studio.artifacts.mockReset().mockResolvedValue([]);
  studio.save.mockReset().mockResolvedValue({ id: "a1", path: "/gallery/a1.png" });
  studio.generate.mockReset().mockResolvedValue([PNG]);
  studio.importFile.mockReset();
  studio.frame.mockReset().mockResolvedValue({
    dataUrl: `data:image/png;base64,${PNG}`,
    timeSeconds: 4,
    durationSeconds: 5,
  });
  window.localStorage.clear();
});

describe("the phone's home", () => {
  it("asks what we are making, with the places, the tiles and the tools, and no flat tabs", async () => {
    window.localStorage.setItem("os-june:studio-project", "p1");
    const nav = fakeNav();
    render(<StudioScreen nav={nav} />);

    expect(screen.getByRole("heading", { name: "What are we making?" })).toBeTruthy();
    // The old tab's five flat modes are gone.
    expect(screen.queryByRole("tablist", { name: "Studio mode" })).toBeNull();
    expect(screen.queryByRole("tab", { name: "Gallery" })).toBeNull();

    await userEvent.click(screen.getByRole("button", { name: "Projects" }));
    await userEvent.click(screen.getByRole("button", { name: "Gallery" }));
    await userEvent.click(screen.getByRole("button", { name: "Apps" }));
    expect(nav.push.mock.calls.map(([route]) => route.view)).toEqual([
      "studio-projects",
      "studio-gallery",
      "studio-apps",
    ]);

    // A tile opens the last project in its mode.
    await userEvent.click(screen.getByRole("button", { name: "Video" }));
    expect(nav.push).toHaveBeenLastCalledWith({
      view: "studio-project",
      mode: "video",
      projectId: "p1",
    });

    const tools = screen.getByRole("navigation", { name: "Go straight to" });
    await userEvent.click(within(tools).getByRole("button", { name: "Retouch" }));
    expect(nav.push).toHaveBeenLastCalledWith({ view: "studio-pick", tool: "retouch" });
    await userEvent.click(within(tools).getByRole("button", { name: "Try it on" }));
    expect(nav.push).toHaveBeenLastCalledWith({ view: "studio-tryon" });
  });

  it("says where the timeline is, and draws it as no control", () => {
    render(<StudioScreen nav={fakeNav()} />);
    expect(screen.queryByRole("button", { name: /Timeline/ })).toBeNull();
    expect(screen.getByText("Timeline")).toBeTruthy();
    expect(
      screen.getByText("On the computer: a project's clips, sound and titles are cut there."),
    ).toBeTruthy();
  });

  it("opens a recipe on its picture first, and a template on its app", async () => {
    const nav = fakeNav();
    render(<StudioScreen nav={nav} />);
    const mosaic = await screen.findByRole("region", { name: "Start from a template" });
    const recipe = homeEntries().find((entry) => entry.source === "recipe");
    if (!recipe) throw new Error("no recipe shipped");
    await userEvent.click(within(mosaic).getByRole("button", { name: recipe.name }));
    expect(nav.push).toHaveBeenLastCalledWith({
      view: "studio-pick",
      tool: "compose",
      recipeId: recipe.id,
    });
  });
});

describe("the places' rules", () => {
  it("open a place of the shared home where the phone has a screen for it", () => {
    expect(routeOfPlace({ place: "project", projectId: "p1", mode: "audio" })).toEqual({
      view: "studio-project",
      projectId: "p1",
      mode: "audio",
    });
    // The timeline is the computer's: the phone opens the project's creation.
    expect(routeOfPlace({ place: "project", mode: "video", space: "timeline" })).toEqual({
      view: "studio-project",
      projectId: undefined,
      mode: "video",
    });
    expect(routeOfPlace({ place: "gallery" })).toEqual({ view: "studio-gallery" });
    expect(routeOfPlace({ place: "desk", desk: "image" })).toBeUndefined();
  });

  it("offer only the templates a phone can run, and every recipe", () => {
    const entries = homeEntries();
    const templates = templateWorkflows();
    const none = phoneHomeEntries(entries, templates, undefined);
    expect(none.every((entry) => entry.source === "recipe")).toBe(true);
    expect(none.length).toBe(entries.filter((entry) => entry.source === "recipe").length);
    const offered = phoneHomeEntries(entries, templates, catalog());
    for (const entry of offered.filter((item) => item.source === "template")) {
      const template = templates.find((item) => item.id === entry.id);
      expect(template?.app).toBeTruthy();
    }
    const first = offered[0];
    if (first) expect(routeOfEntry(first).view).toMatch(/^studio-(apps|pick)$/);
  });
});

describe("a project's screen", () => {
  it("files a synchronous picture into its project", async () => {
    render(<StudioProjectScreen projectId="p1" mode="image" nav={fakeNav()} />);
    await screen.findByRole("button", { name: /^Image model/ });
    await waitFor(() => expect(screen.getByRole("heading", { name: "Night train" })).toBeTruthy());
    await userEvent.type(screen.getByRole("textbox", { name: "Prompt" }), "a quiet harbour");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await waitFor(() => expect(organized).toEqual([{ id: "a1", projectIds: ["p1"] }]));
    // A named project is never replaced by a new one.
    expect(savedProjects).toBe(0);
  });

  it("names its project to the queue a heavy picture goes through", async () => {
    let queue: ((body: Record<string, unknown>) => Promise<string>) | undefined;
    studio.generate.mockImplementation(
      (_model: string, _body: unknown, _signal: unknown, q: typeof queue) => {
        queue = q;
        return new Promise(() => undefined);
      },
    );
    render(<StudioProjectScreen projectId="p1" mode="image" nav={fakeNav()} />);
    await screen.findByRole("button", { name: /^Image model/ });
    await waitFor(() => expect(screen.getByRole("heading", { name: "Night train" })).toBeTruthy());
    await userEvent.type(screen.getByRole("textbox", { name: "Prompt" }), "a harbour");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await waitFor(() => expect(queue).toBeTypeOf("function"));
    void queue?.({ model: "gpt-image-2", prompt: "a harbour" }).catch(() => undefined);
    await waitFor(() =>
      expect(tauri.invoke).toHaveBeenCalledWith(
        "media_job_queue",
        expect.objectContaining({ request: expect.objectContaining({ projectId: "p1" }) }),
      ),
    );
  });

  it("makes its untitled project once, at the first render, and names it to the route", async () => {
    const nav = fakeNav();
    render(<StudioProjectScreen mode="image" nav={nav} />);
    await screen.findByRole("button", { name: /^Image model/ });
    expect(savedProjects).toBe(0);
    await userEvent.type(screen.getByRole("textbox", { name: "Prompt" }), "a quiet harbour");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await waitFor(() => expect(organized).toEqual([{ id: "a1", projectIds: ["made"] }]));
    expect(savedProjects).toBe(1);
    expect(nav.replace).toHaveBeenCalledWith({
      view: "studio-project",
      projectId: "made",
      mode: "image",
    });
  });

  it("remembers a project its first queued render made, so the next tile opens it", async () => {
    let queue: ((body: Record<string, unknown>) => Promise<string>) | undefined;
    studio.generate.mockImplementation(
      (_model: string, _body: unknown, _signal: unknown, q: typeof queue) => {
        queue = q;
        return new Promise(() => undefined);
      },
    );
    render(<StudioProjectScreen mode="image" nav={fakeNav()} />);
    await screen.findByRole("button", { name: /^Image model/ });
    await userEvent.type(screen.getByRole("textbox", { name: "Prompt" }), "a harbour");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await waitFor(() => expect(queue).toBeTypeOf("function"));
    void queue?.({ model: "gpt-image-2", prompt: "a harbour" }).catch(() => undefined);
    await waitFor(() => expect(window.localStorage.getItem("os-june:studio-project")).toBe("made"));
    expect(savedProjects).toBe(1);
  });

  it("continues a clip of its own media in its video panel", async () => {
    studio.catalog.mockResolvedValue(seedanceCatalog());
    studio.artifacts.mockResolvedValue([
      file("clip.mp4", { kind: "video", projectIds: ["p1"], model: "seedance-2-5" }),
    ]);
    render(<StudioProjectScreen projectId="p1" mode="video" nav={fakeNav()} />);
    await screen.findByRole("button", { name: /^Video model/ });
    const strip = await screen.findByRole("region", { name: "Media" });
    const cell = strip.querySelector<HTMLButtonElement>(".mobile-studio-cell");
    if (!cell) throw new Error("no clip in the strip");
    await userEvent.click(cell);
    await userEvent.click(await screen.findByRole("button", { name: "Continue this shot" }));
    expect(await screen.findByText("Continuing clip.mp4 at 4s of 5s.")).toBeTruthy();
  });

  it("says the timeline is on the computer, with no control for it", async () => {
    render(<StudioProjectScreen projectId="p1" mode="image" nav={fakeNav()} />);
    await screen.findByRole("button", { name: /^Image model/ });
    expect(
      screen.getByText("This project's timeline opens in the Studio on the computer."),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Timeline/ })).toBeNull();
    expect(screen.queryByRole("tab", { name: /Timeline/ })).toBeNull();
  });
});

describe("a project's media", () => {
  it("holds only the project's files, with the creation views and its live tiles", async () => {
    studio.artifacts.mockResolvedValue([
      file("mine.png", { projectIds: ["p1"] }),
      file("other.png", { projectIds: ["p2"] }),
    ]);
    nativeSide([
      {
        id: "q1",
        kind: "video",
        model: "kling",
        prompt: "the train leaves",
        extension: "mp4",
        status: "processing",
        projectId: "p1",
        createdAt: new Date().toISOString(),
        updatedAt: new Date().toISOString(),
      },
    ]);
    render(<StudioMediaScreen projectId="p1" nav={fakeNav()} />);
    await screen.findByRole("button", { name: "prompt mine.png" });
    expect(screen.queryByRole("button", { name: "prompt other.png" })).toBeNull();
    for (const view of ["All", "Favorites", "Imported", "4K", "Images", "Videos", "Audio"]) {
      expect(screen.getByRole("button", { name: view })).toBeTruthy();
    }
    const live = await screen.findByRole("region", { name: "In progress" });
    expect(within(live).getByText("the train leaves")).toBeTruthy();
  });

  it("files what Photos or Files brought in into the project", async () => {
    studio.artifacts.mockResolvedValue([file("mine.png", { projectIds: ["p1"] })]);
    studio.importFile.mockResolvedValue(file("imported.jpg", { model: "" }));
    render(<StudioMediaScreen projectId="p1" nav={fakeNav()} />);
    await screen.findByRole("button", { name: "prompt mine.png" });
    const input = document.querySelector<HTMLInputElement>('input[type="file"]');
    if (!input) throw new Error("no import input");
    expect(input.accept).toBe("image/*,video/*,audio/*");
    await userEvent.upload(input, new File(["x"], "harbour.jpg", { type: "image/jpeg" }));
    await waitFor(() => expect(organized).toEqual([{ id: "imported.jpg", projectIds: ["p1"] }]));
  });
});

describe("a project's media, handing back", () => {
  it("goes back to its project's screen in the mode the hand-off needs", async () => {
    studio.artifacts.mockResolvedValue([file("mine.png", { projectIds: ["p1"] })]);
    const nav = fakeNav();
    render(<StudioMediaScreen projectId="p1" nav={nav} />);
    await userEvent.click(await screen.findByRole("button", { name: "prompt mine.png" }));
    await userEvent.click(await screen.findByRole("button", { name: "About this item" }));
    await userEvent.click(await screen.findByRole("button", { name: "Reuse the prompt" }));
    expect(nav.back).toHaveBeenCalledTimes(1);
    expect(nav.replace).toHaveBeenCalledWith({
      view: "studio-project",
      mode: "image",
      projectId: "p1",
    });
    expect(nav.push).not.toHaveBeenCalled();
  });
});

describe("an arrival in the grid", () => {
  it("fades in once and chimes, and the first read announces nothing", async () => {
    const play = vi.fn().mockResolvedValue(undefined);
    const audio = vi.fn(function chime() {
      return { play, volume: 1 };
    });
    vi.stubGlobal("Audio", audio);
    window.matchMedia = vi.fn(() => ({
      matches: false,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })) as unknown as typeof window.matchMedia;
    const props = { onOpen: vi.fn(), onChanged: vi.fn(), projectId: "p1" };
    const old = file("old.png", { projectIds: ["p1"] });
    const { rerender } = render(<StudioGallery items={[old]} {...props} />);
    await screen.findByRole("button", { name: "prompt old.png" });
    expect(document.querySelector('[data-arrived="true"]')).toBeNull();
    expect(play).not.toHaveBeenCalled();

    const landed = file("new.png", { projectIds: ["p1"], createdAt: Date.now() });
    await act(async () => {
      rerender(<StudioGallery items={[landed, old]} {...props} />);
    });
    const tile = screen.getByRole("button", { name: "prompt new.png" });
    expect(tile.closest(".mobile-gallery-item")?.getAttribute("data-arrived")).toBe("true");
    expect(play).toHaveBeenCalledTimes(1);
    vi.unstubAllGlobals();
  });
});
