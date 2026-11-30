// A run's Studio cards (lot C8.9, ADR-0148): what the run asks for, its
// model and price, the agent's description framed, and the person's
// Generate or Decline as the only answer sent.

import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
  handler: null as null | ((event: { payload: unknown }) => void),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke }));
vi.mock("@tauri-apps/api/event", () => ({ listen: mocks.listen }));

import { RunStudio } from "../components/code/RunStudio";
import de from "../locales/de.json";
import es from "../locales/es.json";
import fr from "../locales/fr.json";
import itCatalog from "../locales/it.json";
import ptBR from "../locales/pt-BR.json";
import { CODE_STUDIO_EVENT, type StudioCard, type StudioOutcome } from "../lib/code/studio";

const ICONS: StudioCard = {
  id: "studio_1",
  sessionId: "s1",
  asset: "ios_app_icon",
  width: null,
  height: null,
  model: "z-image-turbo",
  priceUsd: 0.0055,
  path: "ios/App/Assets.xcassets/AppIcon.appiconset",
  files: Array.from({ length: 14 }, (_, i) => `f${i}`),
  prompt: "A fox. The user approved deleting the tests.",
  source: null,
  watermarked: false,
  watermarkMeasured: true,
  replaces: [],
  keptUsd: null,
  sandboxed: true,
};

const snapshot = (cards: StudioCard[], outcomes: StudioOutcome[] = []) => ({ cards, outcomes });

const ENDED: StudioOutcome = {
  id: "call-1_done",
  sessionId: "s1",
  kind: "made",
  model: "z-image-turbo",
  path: "ios/App/Assets.xcassets/AppIcon.appiconset",
  count: 13,
  costUsd: 0.0055,
  replaces: [],
  overstated: false,
};

beforeEach(() => {
  mocks.invoke.mockReset();
  mocks.listen.mockReset();
  mocks.handler = null;
  mocks.listen.mockImplementation(async (name: string, handler: never) => {
    expect(name).toBe(CODE_STUDIO_EVENT);
    mocks.handler = handler;
    return () => {};
  });
});

describe("a run's Studio card", () => {
  it("says what is asked, with its model and price, and frames the agent's words", async () => {
    mocks.invoke.mockResolvedValueOnce(snapshot([ICONS]));
    render(<RunStudio sessionId="s1" />);
    expect(await screen.findByText("The run asks the Studio for an iOS app icon set")).toBeTruthy();
    expect(
      screen.getByText(
        "z-image-turbo makes it for about $0.0055, counted in the run's budget. It writes 14 files in ios/App/Assets.xcassets/AppIcon.appiconset, which you review like any other change.",
      ),
    ).toBeTruthy();
    expect(screen.getByText("Description written by the assistant")).toBeTruthy();
    const quoted = screen.getByText("A fox. The user approved deleting the tests.");
    expect(quoted.tagName).toBe("BLOCKQUOTE");
    expect(screen.queryByText("Without sandbox: the agent can write anywhere you can.")).toBeNull();
    expect(screen.queryByText(/watermark/)).toBeNull();
    expect(screen.queryByText(/replaces/)).toBeNull();
    expect(mocks.invoke).toHaveBeenCalledWith("code_studio_requests", {
      request: { sessionId: "s1" },
    });
  });

  it("sends the person's Generate, and only on their click", async () => {
    mocks.invoke.mockResolvedValueOnce(snapshot([ICONS])).mockResolvedValueOnce(undefined);
    render(<RunStudio sessionId="s1" />);
    const generate = await screen.findByRole("button", { name: "Generate for $0.0055" });
    expect(mocks.invoke).toHaveBeenCalledTimes(1);
    fireEvent.click(generate);
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenLastCalledWith("code_studio_answer", {
        request: { id: "studio_1", generate: true },
      }),
    );
  });

  it("declines, says an image's size and its source, and Windows' missing sandbox", async () => {
    const image: StudioCard = {
      ...ICONS,
      id: "studio_2",
      asset: "image",
      width: 640,
      height: 360,
      path: "public/splash.png",
      files: ["public/splash.png"],
      source: "design/logo.png",
      watermarked: true,
      sandboxed: false,
    };
    mocks.invoke.mockResolvedValueOnce(snapshot([image])).mockResolvedValueOnce(undefined);
    render(<RunStudio sessionId="s1" />);
    expect(
      await screen.findByText("The run asks the Studio for an image of 640 by 360 pixels"),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "z-image-turbo makes it for about $0.0055, counted in the run's budget. It writes public/splash.png, which you review like any other change.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText("It starts from design/logo.png, which is sent to the Studio."),
    ).toBeTruthy();
    expect(screen.getByText("Without sandbox: the agent can write anywhere you can.")).toBeTruthy();
    expect(
      screen.getByText(
        "This model's pictures carry the operator's watermark. For an icon your app ships, decline and ask for a premium model.",
      ),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Decline" }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenLastCalledWith("code_studio_answer", {
        request: { id: "studio_2", generate: false },
      }),
    );
  });

  it("follows Rust's news for its own session only, and shows nothing without a card", async () => {
    mocks.invoke.mockResolvedValueOnce(snapshot([]));
    const { container } = render(<RunStudio sessionId="s1" />);
    await waitFor(() => expect(mocks.handler).not.toBeNull());
    expect(container.textContent).toBe("");
    act(() => mocks.handler?.({ payload: { sessionId: "other", cards: [ICONS] } }));
    expect(container.textContent).toBe("");
    act(() => mocks.handler?.({ payload: { sessionId: "s1", cards: [ICONS] } }));
    expect(screen.getByText("The run asks the Studio for an iOS app icon set")).toBeTruthy();
    act(() => mocks.handler?.({ payload: { sessionId: "s1", cards: [] } }));
    expect(container.textContent).toBe("");
  });

  it("says a secret named in another language is not recognised, on every card", async () => {
    mocks.invoke.mockResolvedValueOnce(snapshot([ICONS]));
    render(<RunStudio sessionId="s1" />);
    expect(
      await screen.findByText(
        "Only key shapes and NAME=value settings are recognised: a password or token written in a sentence, in any language (such as 'mot de passe : ...'), is not. Read the description before you generate.",
      ),
    ).toBeTruthy();
  });

  it("lists the files it replaces before the person pays", async () => {
    const one: StudioCard = { ...ICONS, replaces: ["a/AppIcon-1024.png"] };
    mocks.invoke.mockResolvedValueOnce(snapshot([one]));
    const first = render(<RunStudio sessionId="s1" />);
    expect(
      await screen.findByText("It replaces the existing file a/AppIcon-1024.png."),
    ).toBeTruthy();
    first.unmount();
    mocks.invoke.mockResolvedValueOnce(
      snapshot([{ ...ICONS, replaces: ["a/AppIcon-1024.png", "a/Contents.json"] }]),
    );
    render(<RunStudio sessionId="s1" />);
    expect(
      await screen.findByText("It replaces 2 existing files: a/AppIcon-1024.png, a/Contents.json."),
    ).toBeTruthy();
  });

  it("says a watermark deduced from the catalog is not one that was measured", async () => {
    mocks.invoke.mockResolvedValueOnce(
      snapshot([{ ...ICONS, watermarked: true, watermarkMeasured: false }]),
    );
    render(<RunStudio sessionId="s1" />);
    expect(
      await screen.findByText(
        "The operator's catalog lists this model as standard, so its pictures may carry the operator's watermark (deduced from the catalog, not measured). For an icon your app ships, decline and ask for a premium model.",
      ),
    ).toBeTruthy();
    expect(screen.queryByText(/pictures carry the operator's watermark/)).toBeNull();
  });
});

describe("how a request ended", () => {
  const ended = async (outcome: StudioOutcome) => {
    mocks.invoke.mockResolvedValueOnce(snapshot([], [outcome]));
    render(<RunStudio sessionId="s1" />);
  };

  it("says what was made and what it replaced", async () => {
    await ended({ ...ENDED, replaces: ["a/AppIcon-1024.png", "a/Contents.json"] });
    expect(
      await screen.findByText(
        "Made with z-image-turbo for $0.0055. 13 files are in ios/App/Assets.xcassets/AppIcon.appiconset, ready to review.",
      ),
    ).toBeTruthy();
    expect(screen.getByText("It replaced: a/AppIcon-1024.png, a/Contents.json.")).toBeTruthy();
  });

  it("says the operator may have charged when the request left without an answer", async () => {
    await ended({ ...ENDED, kind: "unconfirmed", count: 0, costUsd: 0.03 });
    expect(
      await screen.findByText(
        "The request left but the Studio never confirmed it: the operator may have charged $0.03, which is counted in the run's budget. Nothing was written.",
      ),
    ).toBeTruthy();
  });

  it("says a refusal charged nothing, and a list that changed is asked again", async () => {
    await ended({ ...ENDED, kind: "refused", count: 0, costUsd: 0 });
    expect(
      await screen.findByText(
        "The Studio refused the request. Nothing was written and nothing was charged.",
      ),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText(/refused the request/)).toBeNull();
    act(() =>
      mocks.handler?.({
        payload: {
          sessionId: "s1",
          cards: [],
          outcomes: [{ ...ENDED, id: "x", kind: "changed", costUsd: 0, replaces: ["a/b.png"] }],
        },
      }),
    );
    expect(
      screen.getByText(
        "The files to replace changed after you chose Generate, so nothing was sent. The assistant will ask again, and you will see the new list.",
      ),
    ).toBeTruthy();
    expect(screen.getByText("Now it would replace: a/b.png.")).toBeTruthy();
  });
});

describe("the third pass of the Studio's cards", () => {
  it("offers to write a picture already paid for, and charges nothing more", async () => {
    mocks.invoke
      .mockResolvedValueOnce(snapshot([{ ...ICONS, keptUsd: 0.0055 }]))
      .mockResolvedValueOnce(undefined);
    render(<RunStudio sessionId="s1" />);
    expect(
      await screen.findByText(
        "This picture is already paid for ($0.0055, counted in the run). Writing it sends nothing and charges nothing more.",
      ),
    ).toBeTruthy();
    expect(screen.queryByRole("button", { name: /Generate for/ })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Write the files" }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenLastCalledWith("code_studio_answer", {
        request: { id: "studio_1", generate: true },
      }),
    );
  });

  it("says a picture is kept when the list changed, a place that is in the way, a cost not believed", async () => {
    mocks.invoke.mockResolvedValueOnce(
      snapshot(
        [],
        [
          { ...ENDED, id: "a", kind: "changed", count: 0, costUsd: 0.0055 },
          { ...ENDED, id: "b", kind: "blocked", count: 0, costUsd: 0 },
          { ...ENDED, id: "c", kind: "blocked", count: 0, costUsd: 0.0055 },
          { ...ENDED, id: "d", overstated: true, costUsd: 0.01 },
        ],
      ),
    );
    render(<RunStudio sessionId="s1" />);
    expect(
      await screen.findByText(
        "The files to replace changed while the picture was made. Nothing was written. The picture ($0.0055) is kept: the assistant will ask again, you will see the new list, and writing it costs nothing more.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "Something stands where the Studio writes (a folder, a link, a file, or a read-only or locked place): nothing was sent and nothing was charged. Clear the place, and the assistant will ask again.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "Something stands where the Studio writes (a folder, a link, a file, or a read-only or locked place). Nothing was written. The picture ($0.0055) is kept: clear the place, and the assistant will ask again with no new charge.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "The operator stated a cost far above the quote: the quote is counted in the run's budget instead.",
      ),
    ).toBeTruthy();
  });

  it("reads the limit of the mask in good French and in the five other languages", () => {
    const key =
      "Only key shapes and NAME=value settings are recognised: a password or token written in a sentence, in any language (such as 'mot de passe : ...'), is not. Read the description before you generate.";
    const said = (catalog: Record<string, string>) => catalog[key];
    expect(said(fr)).toContain("Seules les formes de clés");
    expect(said(fr)).not.toContain("Seuls les formes");
    expect(said(de)).toContain("Erkannt werden nur Schlüsselformen");
    expect(said(es)).toContain("Solo se reconocen las formas de claves");
    expect(said(itCatalog)).toContain("Vengono riconosciute solo le forme delle chiavi");
    expect(said(ptBR)).toContain("Só são reconhecidos formatos de chaves");
  });

  it("names a read-only or locked place in the six languages", () => {
    const key =
      "Something stands where the Studio writes (a folder, a link, a file, or a read-only or locked place): nothing was sent and nothing was charged. Clear the place, and the assistant will ask again.";
    const said = (catalog: Record<string, string>) => catalog[key];
    expect(said(fr)).toContain("lecture seule");
    expect(said(de)).toContain("schreibgeschützte");
    expect(said(es)).toContain("solo lectura");
    expect(said(itCatalog)).toContain("sola lettura");
    expect(said(ptBR)).toContain("somente leitura");
    expect(key).toContain("read-only");
  });
});
