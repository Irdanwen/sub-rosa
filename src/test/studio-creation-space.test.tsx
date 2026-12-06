/**
 * A project's creation space (ADR-0170): the desk's own screen drawn as the
 * left panel, Generate at its foot with its price, the wand on the prompt,
 * and what a render makes filed into THIS project, an untitled one being
 * made by its first render, once.
 */

import { act, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import type { ReactNode } from "react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { CreationSpace } from "../components/studio/create/CreationSpace";
import { ImageStudio } from "../components/studio/ImageStudio";
import type { StudioPlace } from "../components/studio/studio-place";
import { useMediaJob } from "../lib/studio/async-job";
import { CreationContext, type CreationPlace } from "../lib/studio/creation-place";
import type { MediaCatalog, StudioArtifact } from "../lib/studio/types";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
  generate: vi.fn(),
  save: vi.fn(),
  artifacts: [] as StudioArtifact[],
  projects: new Map<string, { id: string; name: string; archived: boolean; document: object }>(),
  metadata: [] as Array<{ id: string; title: string; projectIds: string[] }>,
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: mocks.invoke,
  convertFileSrc: (path: string) => `asset://${path}`,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));
vi.mock("../lib/studio/artifacts", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/artifacts")>()),
  listArtifacts: async () => mocks.artifacts,
  saveArtifactFromBase64: mocks.save,
}));
vi.mock("../lib/studio/generate-image", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/generate-image")>()),
  generateImages: mocks.generate,
}));
vi.mock("../lib/carpe-diem-credits", () => ({ useCarpeDiemCredits: () => null }));
vi.mock("../lib/credits-purchase", () => ({ usePayPolicy: () => ({ linkAllowed: true }) }));
vi.mock("../lib/studio/client", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/studio/client")>()),
  mediaGet: vi.fn().mockRejectedValue(new Error("offline")),
  mediaJson: vi.fn().mockResolvedValue({ queue_id: "q-1" }),
}));
vi.mock("../lib/notifications", () => ({ ensureNotificationPermission: async () => false }));

const PNG =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

const catalog = {
  backend: "carpe-diem",
  priceMultiplier: 1,
  models: [
    {
      id: "flux",
      name: "Flux",
      mediaType: "image",
      offline: false,
      costCredits: 6,
      constraints: { aspectRatios: ["1:1"], resolutions: ["1k"] },
    },
  ],
} as MediaCatalog;

const commands = (name: string) =>
  mocks.invoke.mock.calls.filter(([command]) => command === name).map(([, args]) => args);

beforeEach(() => {
  localStorage.clear();
  mocks.artifacts = [];
  mocks.metadata = [];
  mocks.projects = new Map();
  mocks.listen.mockReset().mockResolvedValue(() => undefined);
  mocks.invoke.mockReset().mockImplementation(async (command: string, args?: unknown) => {
    if (command === "studio_project_get")
      return mocks.projects.get((args as { id: string }).id) ?? null;
    if (command === "studio_project_save") {
      const request = (args as { request: { id: string; name: string; document: object } }).request;
      const saved = { ...request, archived: false, revision: 1, updatedAt: "2026-12-05" };
      mocks.projects.set(request.id, saved);
      return saved;
    }
    if (command === "studio_artifact_list") return mocks.metadata;
    if (command === "studio_artifact_organize") {
      const request = (args as { request: { id: string; projectIds: string[] } }).request;
      mocks.metadata = [
        ...mocks.metadata.filter((entry) => entry.id !== request.id),
        { id: request.id, title: "", projectIds: request.projectIds },
      ];
      return { id: request.id, title: "", projectIds: request.projectIds };
    }
    return [];
  });
  mocks.generate.mockReset().mockResolvedValue([PNG]);
  mocks.save.mockReset().mockImplementation(async (_base64: string, _ext: string, meta: object) => {
    const saved = {
      id: `render-${mocks.save.mock.calls.length}.png`,
      kind: "image",
      path: "/g/render.png",
      fileName: "render.png",
      bytes: 4,
      createdAt: 2,
      model: "flux",
      prompt: "",
      ...meta,
    } as StudioArtifact;
    return saved;
  });
});

function renderSpace(projectId?: string, onPlace = vi.fn()) {
  return {
    onPlace,
    view: render(
      <CreationSpace projectId={projectId} mode="image" catalog={catalog} onPlace={onPlace} />,
    ),
  };
}

const filmProject = () =>
  mocks.projects.set("p-film", {
    id: "p-film",
    name: "My film",
    archived: false,
    document: { schemaVersion: 1, shots: [], artifactIds: [] },
  });

async function generateIn(prompt: string) {
  const panel = screen.getByRole("complementary", { name: "Create" });
  await userEvent.type(within(panel).getByRole("textbox", { name: "Prompt" }), prompt);
  await userEvent.click(within(panel).getByRole("button", { name: /Generate/ }));
}

describe("a project's creation space", () => {
  it("draws the image desk as a panel: Generate at its foot with its price, the wand on the prompt", async () => {
    renderSpace();
    const panel = screen.getByRole("complementary", { name: "Create" });
    expect(screen.getByRole("heading", { name: "Untitled project" })).toBeInTheDocument();
    // No scene, no filmstrip: the media is where renders are looked at.
    expect(within(panel).queryByText("Describe an image. It will appear here.")).toBeNull();
    const generate = await within(panel).findByRole("button", { name: /Generate/ });
    expect(generate).toHaveClass("studio-create-generate");
    expect(generate).toHaveTextContent("6");
    expect(generate).toBeDisabled();
    expect(within(panel).getByText("Write what to make, then generate.")).toBeInTheDocument();
    expect(within(panel).getByRole("button", { name: /with AI/ })).toBeInTheDocument();
    // The settings are always shown, under the prompt.
    expect(within(panel).getByRole("region", { name: "Settings" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Project media" })).toBeInTheDocument();
  });

  it("makes the untitled project with its first render, once, and files every picture in it", async () => {
    mocks.generate.mockResolvedValue([PNG, PNG]);
    const { onPlace } = renderSpace();
    expect(commands("studio_project_save")).toHaveLength(0);
    const panel = screen.getByRole("complementary", { name: "Create" });
    await userEvent.type(within(panel).getByRole("textbox", { name: "Prompt" }), "A red door");
    await userEvent.click(within(panel).getByRole("button", { name: /Generate/ }));
    await waitFor(() => expect(commands("studio_artifact_organize")).toHaveLength(2));
    const saves = commands("studio_project_save") as Array<{
      request: { id: string; name: string };
    }>;
    expect(saves).toHaveLength(1);
    expect(saves[0].request.name).toBe("Untitled project");
    const id = saves[0].request.id;
    expect(
      (commands("studio_artifact_organize") as Array<{ request: { projectIds: string[] } }>).map(
        (call) => call.request.projectIds,
      ),
    ).toEqual([[id], [id]]);
    // The place now names the project, in the same mode.
    expect(onPlace).toHaveBeenCalledWith({ place: "project", projectId: id, mode: "image" });
  });

  it("files into the project it was opened on, and makes none", async () => {
    mocks.projects.set("p-film", {
      id: "p-film",
      name: "My film",
      archived: false,
      document: { schemaVersion: 1, shots: [], artifactIds: [] },
    });
    renderSpace("p-film");
    expect(await screen.findByRole("heading", { name: "My film" })).toBeInTheDocument();
    const panel = screen.getByRole("complementary", { name: "Create" });
    await userEvent.type(within(panel).getByRole("textbox", { name: "Prompt" }), "A harbour");
    await userEvent.click(within(panel).getByRole("button", { name: /Generate/ }));
    await waitFor(() => expect(commands("studio_artifact_organize")).toHaveLength(1));
    expect(commands("studio_project_save")).toHaveLength(0);
    expect(commands("studio_artifact_organize")[0]).toMatchObject({
      request: { projectIds: ["p-film"], expectedProjectIds: [] },
    });
    expect(localStorage.getItem("os-june:studio-project")).toBe("p-film");
  });

  it("hands a queued picture its project, so Rust files it even if the webview never comes back", async () => {
    mocks.projects.set("p-film", {
      id: "p-film",
      name: "My film",
      archived: false,
      document: { schemaVersion: 1, shots: [], artifactIds: [] },
    });
    const queued: Array<string | undefined> = [];
    mocks.generate.mockImplementation(
      async (
        _model: string,
        _body: object,
        _signal: unknown,
        queue?: (body: object) => Promise<string>,
      ) => {
        expect(queue).toBeTypeOf("function");
        mocks.invoke.mockImplementationOnce(async (command: string, args?: unknown) => {
          queued.push((args as { request: { projectId?: string } }).request.projectId);
          expect(command).toBe("media_job_queue");
          throw new Error("stop here");
        });
        await queue?.({ prompt: "x" }).catch(() => undefined);
        return [PNG];
      },
    );
    renderSpace("p-film");
    await screen.findByRole("heading", { name: "My film" });
    const panel = screen.getByRole("complementary", { name: "Create" });
    await userEvent.type(within(panel).getByRole("textbox", { name: "Prompt" }), "A harbour");
    await userEvent.click(within(panel).getByRole("button", { name: /Generate/ }));
    await waitFor(() => expect(queued).toEqual(["p-film"]));
  });

  it("shows the project's own files, and its renders still on their way", async () => {
    mocks.projects.set("p-film", {
      id: "p-film",
      name: "My film",
      archived: false,
      document: { schemaVersion: 1, shots: [], artifactIds: [] },
    });
    const file = (id: string, prompt: string, projectIds: string[]) =>
      ({
        id,
        kind: "image",
        path: `/g/${id}`,
        fileName: id,
        bytes: 1,
        model: "flux",
        prompt,
        createdAt: 1,
        projectIds,
      }) as StudioArtifact;
    mocks.artifacts = [
      file("mine.png", "A harbour", ["p-film"]),
      file("other.png", "A tower", ["p-other"]),
    ];
    const base = mocks.invoke.getMockImplementation();
    mocks.invoke.mockImplementation(async (command: string, args?: unknown) =>
      command === "media_job_list"
        ? [
            {
              id: "j1",
              kind: "video",
              model: "kling",
              prompt: "A boat leaves",
              extension: "mp4",
              status: "processing",
              projectId: "p-film",
              createdAt: "1",
              updatedAt: "1",
            },
            {
              id: "j2",
              kind: "video",
              model: "kling",
              prompt: "Elsewhere",
              extension: "mp4",
              status: "processing",
              projectId: "p-other",
              createdAt: "1",
              updatedAt: "1",
            },
          ]
        : base?.(command, args),
    );
    renderSpace("p-film");
    const media = await screen.findByRole("region", { name: "Project media" });
    expect(
      await within(media).findByRole("button", { name: "Open A harbour" }),
    ).toBeInTheDocument();
    expect(within(media).queryByRole("button", { name: "Open A tower" })).toBeNull();
    const rendering = await within(media).findByRole("region", { name: "Rendering" });
    expect(within(rendering).getByText("A boat leaves")).toBeInTheDocument();
    expect(within(rendering).queryByText("Elsewhere")).toBeNull();
  });

  it("opens an archived or vanished project as an untitled one, and says so in its place", async () => {
    const { onPlace } = renderSpace("gone");
    await waitFor(() => expect(onPlace).toHaveBeenCalledWith({ place: "project", mode: "image" }));
    expect(screen.getByRole("heading", { name: "Untitled project" })).toBeInTheDocument();
  });

  it("leads to the project's timeline and film sections by id, once the project exists", async () => {
    mocks.projects.set("p-film", {
      id: "p-film",
      name: "My film",
      archived: false,
      document: { schemaVersion: 1, shots: [{}], artifactIds: [], script: "INT." },
    });
    const { onPlace } = renderSpace("p-film");
    await screen.findByRole("heading", { name: "My film" });
    const space = screen.getByRole("group", { name: "Project space" });
    await userEvent.click(within(space).getByRole("button", { name: "Timeline" }));
    // One click: the project's own timeline, not the film's sections.
    expect(onPlace).toHaveBeenLastCalledWith({
      place: "project",
      projectId: "p-film",
      mode: "image",
      space: "timeline",
    } satisfies StudioPlace);
    await userEvent.click(screen.getByRole("button", { name: "Film sections" }));
    const menu = await screen.findByRole("menu", { name: "Film sections" });
    expect(within(menu).getByRole("menuitem", { name: /Script/ })).toHaveTextContent(
      "In this project",
    );
    expect(within(menu).getByRole("menuitem", { name: /Bible/ })).toHaveTextContent(
      "Empty for now",
    );
    await userEvent.click(within(menu).getByRole("menuitem", { name: /Shots/ }));
    expect(onPlace).toHaveBeenLastCalledWith({
      place: "projects",
      section: "films",
      open: { projectId: "p-film", section: "shots" },
    });
  });

  it("never replaces the project it names with a new one while it is still being read", async () => {
    filmProject();
    let answer: (value: unknown) => void = () => {};
    const base = mocks.invoke.getMockImplementation();
    mocks.invoke.mockImplementation(async (command: string, args?: unknown) =>
      command === "studio_project_get"
        ? new Promise((resolve) => {
            answer = () => resolve(mocks.projects.get("p-film"));
          })
        : base?.(command, args),
    );
    const { onPlace } = renderSpace("p-film");
    await generateIn("A harbour");
    await waitFor(() => expect(mocks.save).toHaveBeenCalledTimes(1));
    expect(commands("studio_artifact_organize")).toHaveLength(0);
    answer(undefined);
    await waitFor(() => expect(commands("studio_artifact_organize")).toHaveLength(1));
    expect(commands("studio_project_save")).toHaveLength(0);
    expect(commands("studio_artifact_organize")[0]).toMatchObject({
      request: { projectIds: ["p-film"] },
    });
    expect(onPlace).not.toHaveBeenCalled();
  });

  it("makes no project when the one it names cannot be read, and says so", async () => {
    const base = mocks.invoke.getMockImplementation();
    mocks.invoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "studio_project_get") throw new Error("database is locked");
      return base?.(command, args);
    });
    renderSpace("p-film");
    await generateIn("A harbour");
    expect(
      await screen.findByText("Saved in the gallery. It could not be added to the project."),
    ).toBeInTheDocument();
    expect(commands("studio_project_save")).toHaveLength(0);
    expect(commands("studio_artifact_organize")).toHaveLength(0);
  });

  it("files a render that lands after the space was left, without going back to it", async () => {
    let finish: (images: string[]) => void = () => {};
    mocks.generate.mockReturnValue(
      new Promise<string[]>((resolve) => {
        finish = resolve;
      }),
    );
    const { onPlace, view } = renderSpace();
    await generateIn("A red door");
    view.unmount();
    finish([PNG]);
    await waitFor(() => expect(commands("studio_artifact_organize")).toHaveLength(1));
    expect(commands("studio_project_save")).toHaveLength(1);
    expect(onPlace).not.toHaveBeenCalled();
  });

  it("offers Cutout only where the backend can remove a background", () => {
    renderSpace();
    const tools = screen.getByRole("tablist", { name: "Image tool" });
    expect(within(tools).queryByRole("tab", { name: "Cutout" })).toBeNull();
    expect(within(tools).getByRole("tab", { name: "Upscale" })).toBeInTheDocument();
  });

  it("lets Extend continue a clip the space already has", async () => {
    filmProject();
    mocks.artifacts = [
      {
        id: "clip.mp4",
        kind: "video",
        path: "/g/clip.mp4",
        fileName: "clip.mp4",
        bytes: 1,
        model: "wave-text-to-video",
        prompt: "A boat",
        createdAt: 1,
        projectIds: ["p-film"],
      } as StudioArtifact,
    ];
    const video = {
      backend: "carpe-diem",
      priceMultiplier: 1,
      models: [
        {
          id: "wave-text-to-video",
          name: "Wave",
          mediaType: "video",
          offline: false,
          constraints: { durations: ["5s"], aspect_ratios: ["16:9"] },
        },
        {
          id: "wave-image-to-video",
          name: "Wave",
          mediaType: "imageToVideo",
          offline: false,
          constraints: { durations: ["5s"], aspect_ratios: ["16:9"] },
        },
      ],
    } as MediaCatalog;
    render(<CreationSpace projectId="p-film" mode="video" catalog={video} onPlace={vi.fn()} />);
    await screen.findByRole("heading", { name: "My film" });
    await userEvent.click(screen.getByRole("button", { name: "Workflow" }));
    const menu = await screen.findByRole("menu");
    await waitFor(() =>
      expect(within(menu).getByRole("menuitem", { name: /Extend/ })).not.toHaveAttribute(
        "aria-disabled",
        "true",
      ),
    );
  });

  it("leaves the desk as it was outside a creation space", () => {
    render(<ImageStudio catalog={catalog} tool="create" tools={null} />);
    expect(screen.queryByRole("button", { name: /with AI/ })).toBeNull();
    expect(document.querySelector(".studio-create-generate")).toBeNull();
    expect(screen.getByRole("button", { name: "Generate" })).toHaveClass("stage-send");
  });

  it("names the project to every durable render queued from the space (music, voice, video)", async () => {
    const place: CreationPlace = {
      key: "space",
      project: vi.fn().mockResolvedValue("p-film"),
      file: vi.fn(),
    };
    const wrapper = ({ children }: { children: ReactNode }) => (
      <CreationContext.Provider value={place}>{children}</CreationContext.Provider>
    );
    mocks.invoke.mockImplementation(async (command: string, args?: unknown) =>
      command === "media_job_start"
        ? {
            id: "q-1",
            kind: "music",
            model: "m",
            prompt: "p",
            extension: "mp3",
            status: "queued",
            createdAt: "",
            updatedAt: "",
            ...(args as object),
          }
        : [],
    );
    const { result } = renderHook(() => useMediaJob("music", () => undefined), { wrapper });
    await act(async () => {
      await result.current.start({
        kind: "music",
        model: "m",
        prompt: "p",
        extension: "mp3",
        queuePath: "/audio/queue",
        queueBody: {},
        retrieve: (id) => ({ path: "/audio/retrieve", body: { id } }),
        urlFields: ["url"],
      });
    });
    expect(commands("media_job_start")[0]).toMatchObject({ request: { projectId: "p-film" } });
    // Outside a space, nothing is named.
    mocks.invoke.mockClear();
    const plain = renderHook(() => useMediaJob("music", () => undefined));
    await act(async () => {
      await plain.result.current.start({
        kind: "music",
        model: "m",
        prompt: "p",
        extension: "mp3",
        queuePath: "/audio/queue",
        queueBody: {},
        retrieve: (id) => ({ path: "/audio/retrieve", body: { id } }),
        urlFields: ["url"],
      });
    });
    expect(
      (commands("media_job_start")[0] as { request: { projectId?: string } }).request.projectId,
    ).toBeUndefined();
  });
});
