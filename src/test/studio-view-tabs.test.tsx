import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { StudioView } from "../components/studio/StudioView";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn().mockResolvedValue([]) }));
vi.mock("../components/studio/useMediaCatalog", () => ({
  useMediaCatalog: () => ({
    catalog: { backend: "carpe-diem", models: [] },
    loading: false,
    error: undefined,
    reload: vi.fn(),
  }),
}));
vi.mock("../components/studio/ImageStudio", () => ({ ImageStudio: () => <p>image tab</p> }));
vi.mock("../components/studio/VideoStudio", () => ({ VideoStudio: () => <p>video tab</p> }));
vi.mock("../components/studio/AudioStudio", () => ({ AudioStudio: () => <p>audio tab</p> }));
vi.mock("../components/studio/timeline/TimelineSpace", () => ({
  TimelineSpace: ({ projectId }: { projectId?: string }) => (
    <p>timeline of {projectId ?? "an untitled project"}</p>
  ),
}));
vi.mock("../components/studio/ProjectStudio", () => ({
  ProjectStudio: () => <p>project workspace</p>,
}));
vi.mock("../components/studio/BibleStudio", () => ({
  BibleStudio: ({ onMakeAFilm }: { onMakeAFilm?: () => void }) => (
    <button type="button" onClick={onMakeAFilm}>
      make a film
    </button>
  ),
}));
vi.mock("../components/studio/retouch/RetouchStudio", () => ({
  RetouchStudio: ({ pendingArtifactId }: { pendingArtifactId?: string }) => (
    <p>{pendingArtifactId ? `retouching ${pendingArtifactId}` : "retouch tab"}</p>
  ),
}));
vi.mock("../components/studio/compose/ComposeStudio", () => ({
  ComposeStudio: ({ pendingArtifactId }: { pendingArtifactId?: string }) => (
    <p>{pendingArtifactId ? `composing from ${pendingArtifactId}` : "compose tool"}</p>
  ),
}));
vi.mock("../components/studio/StudioGalleryDesktop", () => ({
  StudioGalleryDesktop: () => <p>gallery tab</p>,
}));
vi.mock("../components/studio/WorkflowStudio", () => ({
  WorkflowStudio: () => <p>workflows tab</p>,
}));

beforeEach(() => window.localStorage.clear());

describe("the studio's tabs", () => {
  it("opens on the home, with four places (ADR-0170), and a tile opens a project's creation space", async () => {
    render(<StudioView />);
    expect(screen.getByRole("heading", { name: "What are we making?" })).toBeInTheDocument();
    const places = screen.getByRole("group", { name: "Studio places" });
    expect([...places.querySelectorAll("button")].map((button) => button.textContent)).toEqual([
      "Home",
      "Projects",
      "Apps",
      "Gallery",
    ]);
    expect(window.localStorage.getItem("os-june:studio-tab")).toBe("home");

    fireEvent.click(screen.getByRole("button", { name: "Video" }));
    expect(screen.getByText("video tab")).toBeInTheDocument();
    // With no project yet, an untitled one that its first render makes.
    expect(screen.getByRole("heading", { name: "Untitled project" })).toBeInTheDocument();
    // The kinds of media are one click from each other, in the panel.
    const desks = screen.getByRole("group", { name: "Kind of media" });
    fireEvent.click(within(desks).getByRole("button", { name: "Audio" }));
    expect(screen.getByText("audio tab")).toBeInTheDocument();
    expect(window.localStorage.getItem("os-june:studio-tab")).toBe("project:audio");
    fireEvent.click(within(places).getByRole("button", { name: "Home" }));
    expect(screen.getByRole("heading", { name: "What are we making?" })).toBeInTheDocument();

    fireEvent.click(within(places).getByRole("button", { name: "Projects" }));
    expect(screen.getByText("project workspace")).toBeInTheDocument();
    fireEvent.click(within(places).getByRole("button", { name: "Apps" }));
    expect(await screen.findByText("workflows tab")).toBeInTheDocument();
    expect(window.localStorage.getItem("os-june:studio-tab")).toBe("workflows");
  });

  it("says where you are in a breadcrumb that leads back", () => {
    window.localStorage.setItem("os-june:studio-tab", "image");
    render(<StudioView />);
    const crumbs = screen.getByRole("navigation", { name: "Breadcrumb" });
    // One way home from a desk, not two: the root crumb is it.
    expect(within(crumbs).queryByRole("button", { name: "Home" })).toBeNull();
    expect(within(crumbs).getByRole("button", { name: "Studio" })).not.toHaveAttribute(
      "aria-current",
    );
    fireEvent.click(within(crumbs).getByRole("button", { name: "Studio" }));
    expect(within(crumbs).getByRole("button", { name: "Studio" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    const places = screen.getByRole("group", { name: "Studio places" });
    fireEvent.click(within(places).getByRole("button", { name: "Gallery" }));
    expect(within(crumbs).getByText("Gallery")).toHaveAttribute("aria-current", "page");
  });

  it("puts the focus a tile took away on the mark of where the person now is", () => {
    render(<StudioView />);
    const tile = screen.getByRole("button", { name: "Video" });
    tile.focus();
    fireEvent.click(tile);
    // A project's space is under Projects: the bar's mark of it takes the focus.
    const places = screen.getByRole("group", { name: "Studio places" });
    expect(document.activeElement).toBe(within(places).getByRole("button", { name: "Projects" }));
    const desks = screen.getByRole("group", { name: "Kind of media" });
    // Focus the person put on a control still standing is left there.
    const audio = within(desks).getByRole("button", { name: "Audio" });
    audio.focus();
    fireEvent.click(audio);
    expect(document.activeElement).toBe(audio);
  });

  it("names a tile by its label and says what it does once", () => {
    render(<StudioView />);
    const tile = screen.getByRole("button", { name: "Image" });
    expect(tile).toHaveAccessibleDescription(
      "Draw from a prompt, then retouch it, upscale it or use it in a composition.",
    );
  });

  it("keeps the image tool across a trip to another desk, and a tile starts it afresh", async () => {
    window.localStorage.setItem("os-june:studio-tab", "retouch");
    render(<StudioView />);
    expect(await screen.findByText("retouch tab")).toBeInTheDocument();
    const desks = screen.getByRole("group", { name: "Kind of media" });
    fireEvent.click(within(desks).getByRole("button", { name: "Video" }));
    fireEvent.click(within(desks).getByRole("button", { name: "Image" }));
    expect(await screen.findByText("retouch tab")).toBeInTheDocument();
    fireEvent.click(
      within(screen.getByRole("navigation", { name: "Breadcrumb" })).getByRole("button", {
        name: "Studio",
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Image" }));
    expect(await screen.findByText("image tab")).toBeInTheDocument();
  });

  it("reaches the tools and the films from the home in one click", async () => {
    render(<StudioView />);
    const shortcuts = screen.getByRole("navigation", { name: "Go straight to" });
    fireEvent.click(within(shortcuts).getByRole("button", { name: "Retouch" }));
    expect(await screen.findByText("retouch tab")).toBeInTheDocument();
    const places = screen.getByRole("group", { name: "Studio places" });
    fireEvent.click(within(places).getByRole("button", { name: "Home" }));
    window.localStorage.setItem("os-june:studio-project", "p-last");
    fireEvent.click(screen.getByRole("button", { name: "Timeline" }));
    expect(await screen.findByText("timeline of p-last")).toBeInTheDocument();
  });

  it("is a dark room, and so is what it opens", () => {
    render(<StudioView />);
    expect(document.querySelector(".studio-view")).toHaveClass("studio-scope");
    // Dialogs, popovers and tooltips land in a host that carries the same
    // scope, at the end of the body like any portal.
    const host = document.querySelector('[data-portal-host="true"]');
    expect(host).toHaveClass("studio-scope");
    expect(host?.parentElement).toBe(document.body);
  });

  it("opens the old Assemble tab on the last project's timeline, and a saved Workflows section on the Apps tab", async () => {
    // Assemble was absorbed by the timeline (ADR-0170).
    window.localStorage.setItem("os-june:studio-tab", "assemble");
    window.localStorage.setItem("os-june:studio-project", "p-last");
    const view = render(<StudioView />);
    await waitFor(() => expect(screen.getByText("timeline of p-last")).toBeInTheDocument());
    view.unmount();
    window.localStorage.setItem("os-june:studio-tab", "workflows");
    render(<StudioView />);
    await waitFor(() => expect(screen.getByText("workflows tab")).toBeInTheDocument());
    expect(screen.queryByRole("group", { name: "Projects section" })).toBeNull();
  });

  it("lands somebody who was last on the old Films tab where films are made now", async () => {
    window.localStorage.setItem("os-june:studio-tab", "films");
    render(<StudioView />);
    await waitFor(() => expect(screen.getByText("project workspace")).toBeInTheDocument());
  });

  it("carries somebody from the bible to where a film is made", async () => {
    // The two live on different tabs and nothing joined them: a user who had
    // just built a bible was left staring at a list.
    window.localStorage.setItem("os-june:studio-tab", "bible");
    render(<StudioView />);
    fireEvent.click(await screen.findByRole("button", { name: "make a film" }));
    await waitFor(() => expect(screen.getByText("project workspace")).toBeInTheDocument());
    expect(window.localStorage.getItem("os-june:studio-tab")).toBe("projects");
  });

  it("still resolves the pre-audio name of the audio tab", async () => {
    window.localStorage.setItem("os-june:studio-tab", "music");
    render(<StudioView />);
    await waitFor(() => expect(screen.getByText("audio tab")).toBeInTheDocument());
  });

  it("remembers the retouch tab", async () => {
    window.localStorage.setItem("os-june:studio-tab", "retouch");
    render(<StudioView />);
    await waitFor(() => expect(screen.getByText("retouch tab")).toBeInTheDocument());
  });

  it("opens an image handed over from anywhere in the studio in the retouch tab", async () => {
    render(<StudioView />);
    const { requestRetouch } = await import("../lib/studio/retouch/jobs");
    act(() => requestRetouch("photo.png"));
    await waitFor(() => expect(screen.getByText("retouching photo.png")).toBeInTheDocument());
    expect(window.localStorage.getItem("os-june:studio-tab")).toBe("retouch");
  });

  it("opens an image handed over from anywhere in the compose tool", async () => {
    render(<StudioView />);
    const { requestCompose } = await import("../lib/studio/compose/jobs");
    act(() => requestCompose("still.png"));
    await waitFor(() => expect(screen.getByText("composing from still.png")).toBeInTheDocument());
    expect(window.localStorage.getItem("os-june:studio-tab")).toBe("compose");
  });

  it("opens the gallery without waiting for the model catalog", () => {
    window.localStorage.setItem("os-june:studio-tab", "gallery");
    render(<StudioView />);
    expect(screen.getByText("gallery tab")).toBeInTheDocument();
  });
});
