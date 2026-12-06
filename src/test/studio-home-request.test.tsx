// The Studio home's request box (ADR-0170): a first picture in two gestures,
// write and Generate, filed into "Untitled project" made only once there is
// a picture to put in it, or a queued render to name it to; the quality the model accepts and nothing else; a
// paperclip that turns the request into an edit of the attached image.

import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { StudioHome } from "../components/studio/home/StudioHome";
import { useRendersInFlight } from "../lib/studio/media-jobs-live";
import { LAST_PROJECT_KEY } from "../lib/studio/projects";
import type { MediaCatalog } from "../lib/studio/types";

const IMAGE_MODEL_KEY = "subrosa:studio:image-model";

/** Records every count the header would read. */
function InFlightProbe({ seen }: { seen: number[] }) {
  seen.push(useRendersInFlight());
  return null;
}

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  generateImages: vi.fn(),
  editImage: vi.fn(),
  queued: [] as Array<{ projectId: string; body: Record<string, unknown> }>,
  metadata: [] as Array<{ id: string; title: string; projectIds: string[] }>,
  saveArtifactFromBase64: vi.fn(),
  projects: [] as Array<{
    id: string;
    name: string;
    archived: boolean;
    revision: number;
    updatedAt: string;
  }>,
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: mocks.invoke,
  convertFileSrc: (path: string) => path,
}));
vi.mock("../lib/studio/generate-image", () => ({
  generateImages: mocks.generateImages,
  // The queue path as the home hands it over: it asks for the project only
  // when a picture is actually queued.
  queueIntoProject: (project: () => Promise<string>) => async (body: Record<string, unknown>) => {
    mocks.queued.push({ projectId: await project(), body });
    return "UE5H";
  },
}));
vi.mock("../lib/studio/edit-image", () => ({ editImage: mocks.editImage }));
vi.mock("../lib/studio/downscale", () => ({
  prepareEditReference: async (dataUrl: string) => dataUrl,
}));
vi.mock("../lib/studio/artifacts", () => ({
  saveArtifactFromBase64: mocks.saveArtifactFromBase64,
}));

const flare = {
  id: "gpt-image-2-5-flare",
  mediaType: "image" as const,
  name: "GPT Image 2.5 Flare",
  offline: false,
  costCredits: 3.85,
  constraints: { resolutions: ["1K", "2K", "4K"], defaultResolution: "1K" },
};
const plain = {
  id: "plain-image",
  mediaType: "image" as const,
  name: "Plain image",
  offline: false,
  costCredits: 1,
};
const editor = {
  id: "qwen-image-2-edit",
  mediaType: "imageEdit" as const,
  name: "Qwen edit",
  offline: false,
  costCredits: 2,
};
const catalog: MediaCatalog = { backend: "carpe-diem", models: [flare, plain, editor] };

function renderHome(onOpen = vi.fn()) {
  render(
    <StudioHome
      onOpen={onOpen}
      catalog={catalog}
      catalogLoading={false}
      onRetryCatalog={vi.fn()}
    />,
  );
  return onOpen;
}

const commands = (name: string) =>
  mocks.invoke.mock.calls.filter(([command]) => command === name).map(([, args]) => args);

beforeEach(() => {
  window.localStorage.clear();
  mocks.projects = [];
  mocks.queued = [];
  mocks.metadata = [];
  mocks.invoke.mockReset().mockImplementation(async (command: string, args?: unknown) => {
    if (command === "studio_project_list") return mocks.projects;
    if (command === "studio_project_save") {
      const request = (args as { request: { id: string; name: string } }).request;
      const saved = {
        id: request.id,
        name: request.name,
        archived: false,
        revision: 1,
        updatedAt: "2026-12-04T17:00:00Z",
        document: {},
      };
      mocks.projects = [...mocks.projects, saved];
      return saved;
    }
    if (command === "studio_artifact_list") return mocks.metadata;
    if (command === "studio_artifact_organize") {
      const request = (args as { request: { id: string; projectIds: string[] } }).request;
      return { id: request.id, title: "", projectIds: request.projectIds };
    }
    return [];
  });
  mocks.generateImages.mockReset().mockResolvedValue(["UE5H"]);
  mocks.editImage.mockReset().mockResolvedValue("RURJVA==");
  mocks.saveArtifactFromBase64
    .mockReset()
    .mockImplementation(async (_base64: string, _extension: string, metadata: object) => ({
      id: "render-1.png",
      kind: "image",
      path: "/gallery/render-1.png",
      fileName: "render-1.png",
      bytes: 4,
      createdAt: 1,
      ...metadata,
    }));
});

describe("the home's request box", () => {
  it("makes a first picture in two gestures and files it in a new Untitled project", async () => {
    const onOpen = renderHome();
    await waitFor(() => expect(commands("studio_project_list")).toHaveLength(1));
    // Nothing is created before the picture exists.
    expect(commands("studio_project_save")).toHaveLength(0);

    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A lighthouse");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));

    expect(
      await screen.findByText("In Untitled project", { selector: ".studio-home-landed-where" }),
    ).toBeInTheDocument();
    expect(mocks.generateImages).toHaveBeenCalledTimes(1);
    expect(mocks.generateImages).toHaveBeenCalledWith(
      "gpt-image-2-5-flare",
      expect.objectContaining({ prompt: "A lighthouse", variants: 1, resolution: "1K" }),
      undefined,
      expect.any(Function),
    );
    const saves = commands("studio_project_save") as Array<{
      request: { id: string; name: string; expectedRevision: number | null };
    }>;
    expect(saves).toHaveLength(1);
    expect(saves[0].request).toMatchObject({ name: "Untitled project", expectedRevision: null });
    expect(commands("studio_artifact_organize")).toEqual([
      {
        request: {
          id: "render-1.png",
          title: "",
          projectIds: [saves[0].request.id],
          expectedProjectIds: [],
          expectedTitle: "",
        },
      },
    ]);
    // The projects list opens on it.
    expect(window.localStorage.getItem(LAST_PROJECT_KEY)).toBe(saves[0].request.id);
    expect(screen.getByRole("img", { name: "A lighthouse" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Open the project" }));
    // This project, by its id, in its creation space.
    expect(onOpen).toHaveBeenCalledWith({
      place: "project",
      projectId: saves[0].request.id,
      mode: "image",
    });
    // A second picture goes to the same project, not to a second new one.
    expect(screen.getByRole("button", { name: "Project, Untitled project" })).toBeInTheDocument();
  });

  it("creates no project when the render fails", async () => {
    mocks.generateImages.mockRejectedValue(new Error("Out of credits."));
    renderHome();
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A lighthouse");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Out of credits.");
    expect(commands("studio_project_save")).toHaveLength(0);
    expect(commands("studio_artifact_organize")).toHaveLength(0);
    expect(mocks.saveArtifactFromBase64).not.toHaveBeenCalled();
  });

  it("takes the new project away again when the filing fails", async () => {
    const base = mocks.invoke.getMockImplementation();
    mocks.invoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "studio_artifact_organize") throw new Error("conflict");
      if (command === "studio_project_delete") return undefined;
      return base?.(command, args);
    });
    renderHome();
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A lighthouse");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    expect(
      await screen.findByText("Saved in the gallery. It could not be added to a project.", {
        selector: ".studio-home-landed-where",
      }),
    ).toBeInTheDocument();
    const saves = commands("studio_project_save") as Array<{ request: { id: string } }>;
    expect(commands("studio_project_delete")).toEqual([
      { request: { id: saves[0].request.id, expectedRevision: 1, onlyIfEmpty: true } },
    ]);
    expect(screen.getByRole("button", { name: "Project, New project" })).toBeInTheDocument();
  });

  it("files where Generate was pressed, and keeps a project chosen meanwhile", async () => {
    mocks.projects = [
      { id: "p-film", name: "My film", archived: false, revision: 2, updatedAt: "2026-11-01" },
    ];
    let finish: (images: string[]) => void = () => undefined;
    mocks.generateImages.mockImplementation(
      () =>
        new Promise<string[]>((resolve) => {
          finish = resolve;
        }),
    );
    renderHome();
    await screen.findByRole("button", { name: "Project, New project" });
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A lighthouse");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await userEvent.click(screen.getByRole("button", { name: "Project, New project" }));
    await userEvent.click(screen.getByRole("option", { name: "My film" }));
    // The render in flight still says where it goes.
    expect(
      screen.getByText("Making your image. It will land in Untitled project.", {
        selector: ".studio-home-status",
      }),
    ).toBeInTheDocument();
    finish(["UE5H"]);
    expect(
      await screen.findByText("In Untitled project", { selector: ".studio-home-landed-where" }),
    ).toBeInTheDocument();
    const saves = commands("studio_project_save") as Array<{ request: { id: string } }>;
    expect(commands("studio_artifact_organize")).toEqual([
      expect.objectContaining({
        request: expect.objectContaining({ projectIds: [saves[0].request.id] }),
      }),
    ]);
    expect(screen.getByRole("button", { name: "Project, My film" })).toBeInTheDocument();
  });

  it("files into the last project when it still exists", async () => {
    mocks.projects = [
      { id: "p-old", name: "Old", archived: false, revision: 3, updatedAt: "2026-01-01" },
      { id: "p-film", name: "My film", archived: false, revision: 2, updatedAt: "2026-11-01" },
      { id: "p-gone", name: "Shelved", archived: true, revision: 1, updatedAt: "2026-12-01" },
    ];
    window.localStorage.setItem(LAST_PROJECT_KEY, "p-film");
    renderHome();
    const chip = await screen.findByRole("button", { name: "Project, My film" });
    // Newest first, archived ones left out.
    await userEvent.click(chip);
    const options = screen.getAllByRole("option").map((item) => item.textContent);
    expect(options).toEqual(["New project", "My film", "Old"]);
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });

    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A harbour");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    expect(
      await screen.findByText("In My film", { selector: ".studio-home-landed-where" }),
    ).toBeInTheDocument();
    expect(commands("studio_project_save")).toHaveLength(0);
    expect(commands("studio_artifact_organize")).toEqual([
      expect.objectContaining({ request: expect.objectContaining({ projectIds: ["p-film"] }) }),
    ]);
  });

  it("offers the qualities the model publishes, and none when it publishes none", async () => {
    renderHome();
    await userEvent.click(screen.getByRole("button", { name: "Quality, 1K" }));
    expect(screen.getAllByRole("option").map((item) => item.textContent)).toEqual([
      "1K",
      "2K",
      "4K",
    ]);
    await userEvent.click(screen.getByRole("option", { name: "4K" }));
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A forest");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await screen.findByText("In Untitled project", { selector: ".studio-home-landed-where" });
    expect(mocks.generateImages.mock.calls[0][1]).toMatchObject({ resolution: "4K" });
  });

  it("draws no quality for a model that publishes none, and asks for none", async () => {
    window.localStorage.setItem(IMAGE_MODEL_KEY, "plain-image");
    renderHome();
    expect(screen.getByRole("button", { name: "Image model, Plain image" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Quality/ })).toBeNull();
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A forest");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await screen.findByText("In Untitled project", { selector: ".studio-home-landed-where" });
    expect(mocks.generateImages.mock.calls[0][1]).not.toHaveProperty("resolution");
  });

  it("turns the request into an edit of the attached image", async () => {
    const { container } = render(
      <StudioHome
        onOpen={vi.fn()}
        catalog={catalog}
        catalogLoading={false}
        onRetryCatalog={vi.fn()}
      />,
    );
    const input = container.querySelector<HTMLInputElement>('input[type="file"]');
    if (!input) throw new Error("no file input");
    const file = new File(["png"], "street.png", { type: "image/png" });
    fireEvent.change(input, { target: { files: [file] } });
    expect(await screen.findByText("street.png")).toBeInTheDocument();
    // An edit keeps the picture's own size: no quality to choose.
    expect(screen.queryByRole("button", { name: /^Quality/ })).toBeNull();
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "Make it night");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await screen.findByText("In Untitled project", { selector: ".studio-home-landed-where" });
    expect(mocks.generateImages).not.toHaveBeenCalled();
    expect(mocks.editImage).toHaveBeenCalledWith(
      "qwen-image-2-edit",
      "Make it night",
      expect.stringMatching(/^data:image\/png;base64,/),
      expect.any(Function),
    );
  });

  it("names the project to the queue, made once, so a render the home never sees land is filed", async () => {
    mocks.generateImages.mockImplementation(
      async (
        _model: string,
        body: Record<string, unknown>,
        _signal: unknown,
        queue: (body: Record<string, unknown>) => Promise<string>,
      ) => {
        // A heavy model: the picture goes through the queue, twice here to
        // show the project is made once.
        const image = await queue(body);
        await queue(body);
        return [image];
      },
    );
    renderHome();
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A lighthouse");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await screen.findByText("In Untitled project", { selector: ".studio-home-landed-where" });
    const saves = commands("studio_project_save") as Array<{ request: { id: string } }>;
    expect(saves).toHaveLength(1);
    expect(mocks.queued.map((entry) => entry.projectId)).toEqual([
      saves[0].request.id,
      saves[0].request.id,
    ]);
  });

  it("still queues the render when its project cannot be made, and says where it went", async () => {
    const base = mocks.invoke.getMockImplementation();
    mocks.invoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "studio_project_save") throw new Error("disk full");
      return base?.(command, args);
    });
    mocks.generateImages.mockImplementation(
      async (
        _model: string,
        body: Record<string, unknown>,
        _signal: unknown,
        queue: (body: Record<string, unknown>) => Promise<string>,
      ) => [await queue(body)],
    );
    renderHome();
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A lighthouse");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    expect(
      await screen.findByText("Saved in the gallery. It could not be added to a project.", {
        selector: ".studio-home-landed-where",
      }),
    ).toBeInTheDocument();
    expect(mocks.queued.map((entry) => entry.projectId)).toEqual([undefined]);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("keeps the membership Rust already wrote, and adds the picture to the project's document", async () => {
    mocks.projects = [
      { id: "p-film", name: "My film", archived: false, revision: 2, updatedAt: "2026-11-01" },
    ];
    window.localStorage.setItem(LAST_PROJECT_KEY, "p-film");
    // The render landed natively and was filed there before the webview saw it.
    mocks.metadata = [{ id: "render-1.png", title: "", projectIds: ["p-film"] }];
    renderHome();
    await screen.findByRole("button", { name: "Project, My film" });
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A harbour");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await screen.findByText("In My film", { selector: ".studio-home-landed-where" });
    expect(commands("studio_artifact_organize")).toEqual([
      {
        request: {
          id: "render-1.png",
          title: "",
          projectIds: ["p-film"],
          expectedProjectIds: ["p-film"],
          expectedTitle: "",
        },
      },
    ]);
  });

  it("takes a project made for the queue away again when the render then fails", async () => {
    const base = mocks.invoke.getMockImplementation();
    mocks.invoke.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "studio_project_delete") return undefined;
      return base?.(command, args);
    });
    mocks.generateImages.mockImplementation(
      async (
        _model: string,
        body: Record<string, unknown>,
        _signal: unknown,
        queue: (body: Record<string, unknown>) => Promise<string>,
      ) => {
        await queue(body);
        throw new Error("The render failed upstream.");
      },
    );
    renderHome();
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A lighthouse");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The render failed upstream.");
    const saves = commands("studio_project_save") as Array<{ request: { id: string } }>;
    expect(commands("studio_project_delete")).toEqual([
      { request: { id: saves[0].request.id, expectedRevision: 1, onlyIfEmpty: true } },
    ]);
  });

  it("keeps counting a render after the home is left, until the picture is in", async () => {
    let finish: (images: string[]) => void = () => undefined;
    mocks.generateImages.mockImplementation(
      () =>
        new Promise<string[]>((resolve) => {
          finish = resolve;
        }),
    );
    const counts: number[] = [];
    const view = render(
      <>
        <InFlightProbe seen={counts} />
        <StudioHome
          onOpen={vi.fn()}
          catalog={catalog}
          catalogLoading={false}
          onRetryCatalog={vi.fn()}
        />
      </>,
    );
    await userEvent.type(screen.getByRole("textbox", { name: "What to make" }), "A lighthouse");
    await userEvent.click(screen.getByRole("button", { name: "Generate" }));
    await waitFor(() => expect(counts.at(-1)).toBe(1));
    view.rerender(<InFlightProbe seen={counts} />);
    expect(counts.at(-1)).toBe(1);
    finish(["UE5H"]);
    await waitFor(() => expect(counts.at(-1)).toBe(0));
    // Left mid-render, the picture is still filed.
    await waitFor(() => expect(commands("studio_artifact_organize")).toHaveLength(1));
  });

  it("says what is missing instead of a dead button", async () => {
    renderHome();
    expect(screen.getByText("Describe the image, then Generate.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Generate" })).toBeDisabled();
    const dock = screen.getByRole("region", { name: "Make something" });
    expect(within(dock).getByText("3.9 credits")).toBeInTheDocument();
  });
});
