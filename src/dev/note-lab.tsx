/** Scratch harness: mounts the note editor on its own, with no Tauri bridge.
 * Not shipped — `note-lab.html` is not a build input. */
// The app's own order (main.tsx): its global sheets first, then the shells'
// chunks, whose sheets (the Studio stage's among them) win a tie.
import "../styles/app.css";
import "../styles/studio.css";
import { useState } from "react";
import { createRoot } from "react-dom/client";
import { NotePreview } from "../components/note-editor/NotePreview";
import { PageViewToggle, WordProcessorToggle } from "../components/note-editor/WordProcessorToggle";
import { setPageView, setPageZoom, setPaperPreference } from "../lib/note-page/preference";
import { observeNoteIllustrations } from "../lib/note-illustration";
import { initTheme } from "../lib/theme";

// A fake backend, so the revision surface can be driven without a sidecar and
// without a paid call. It speaks enough of the Tauri bridge for `listen` and
// `invoke` to work, and streams a canned reply word by word the way the real
// one does.
const callbacks = new Map<number, (payload: unknown) => void>();
const listeners = new Map<string, number[]>();
let nextCallbackId = 1;

function emit(eventName: string, payload: unknown) {
  for (const id of listeners.get(eventName) ?? []) {
    callbacks.get(id)?.({ event: eventName, id, payload });
  }
}

// An unlisten that runs as a view goes away asks the event plugin for this.
(
  window as unknown as { __TAURI_EVENT_PLUGIN_INTERNALS__?: unknown }
).__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => undefined };
(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
  // The images of a note are served by the app's own scheme; here, from a
  // folder next to this file (`note-lab-assets/note-asset/<id>`). An id with
  // no file there shows what a picture still on its way looks like.
  convertFileSrc() {
    // `?assets=` points at another folder of pictures (a comparison corpus).
    return new URLSearchParams(window.location.search).get("assets") ?? "/src/dev/note-lab-assets/";
  },
  transformCallback(cb: (payload: unknown) => void) {
    const id = nextCallbackId++;
    callbacks.set(id, cb);
    return id;
  },
  async invoke(cmd: string, args: Record<string, unknown>) {
    if (cmd === "plugin:event|listen") {
      const eventName = args.event as string;
      const handler = args.handler as number;
      listeners.set(eventName, [...(listeners.get(eventName) ?? []), handler]);
      return handler;
    }
    if (cmd === "plugin:event|unlisten" || cmd === "cancel_note_rewrite") return;
    const illustration = await illustrationCommand(cmd, args);
    if (illustration !== UNHANDLED) return illustration;
    // Pictures: every route keeps "the" lab picture, after a beat, so the
    // placeholder can be seen.
    if (
      cmd === "note_asset_pick_file" ||
      cmd === "note_asset_import_bytes" ||
      cmd === "note_asset_import_artifact"
    ) {
      await new Promise((r) => setTimeout(r, 600));
      return { id: "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.jpg", width: 1200, height: 800 };
    }
    if (cmd === "list_artifacts" || cmd === "studio_list_artifacts") return [];
    if (cmd !== "note_rewrite") {
      // The phone's note screen asks the app for more than the editor does
      // (folders, a scan, the account): none of it is what the bench is for.
      if (window.location.search.includes("shell=phone")) return null;
      throw new Error(`unmocked command: ${cmd}`);
    }

    const request = args.request as { requestId: string; kind: string; text: string };
    const reply =
      request.kind === "restructure"
        ? "## Ce qu'il faut faire\n\n- [ ] Prévenir Sébastien de la date d'intervention\n- [ ] Envoyer les PDF d'exécution via wetransfert\n- [ ] Prévoir les manchons pour le tirage depuis la chambre\n\n## Qui paye\n\nLoïc paye l'armoire ; la facture de l'électricien passe par les TPG."
        : `${request.text} — réécrit.`;
    const pieces = reply.split(/(\s+)/);
    for (const piece of pieces) {
      await new Promise((r) => setTimeout(r, 24));
      emit("june://note-rewrite", {
        requestId: request.requestId,
        phase: "delta",
        text: piece,
      });
    }
    return { requestId: request.requestId, text: reply, promptVersion: "lab" };
  },
};

/* ---- Pictures made for the note (C3) ------------------------------------ */
// `?illustrate=fail` refuses the render with a 402 once it is queued,
// `?illustrate=slow` never finishes it; otherwise it lands after a few
// seconds as the real picture the trial made (`note-lab-assets`). `?c3=wait`,
// `fail`, `elsewhere` and `offer` open on a short note in that state.

const UNHANDLED = Symbol("unhandled");
const LAB_RENDER = "5d1c9a7e-2b3f-5a40-8c6d-7e8f9a0b1c2d.jpg";
const params = new URLSearchParams(window.location.search);
const outcome = params.get("illustrate") ?? "ok";
type LabJob = Record<string, unknown> & { id: string; status: string };
const jobs = new Map<string, LabJob>();

function labJob(id: string, status: string, extra: Record<string, unknown> = {}): LabJob {
  return {
    id,
    kind: "image",
    model: "gpt-image-2-5-flare",
    prompt: "Une peinture à l'huile impressionniste d'un phare de pointe dans la brume du matin",
    extension: "webp",
    status,
    source: "note:lab",
    clientContext: { aspectRatio: "16:9" },
    createdAt: new Date(Date.now() - 9000).toISOString(),
    updatedAt: new Date().toISOString(),
    ...extra,
  };
}

function setJob(job: LabJob) {
  jobs.set(job.id, job);
  emit("june://media-job", job);
}

const scene = params.get("c3");
if (scene === "wait") jobs.set("lab-wait", labJob("lab-wait", "processing"));
if (scene === "fail") {
  jobs.set(
    "lab-fail",
    labJob("lab-fail", "failed", { error: "Payment required", errorStatus: 402 }),
  );
}
if (scene === "offer") {
  jobs.set(
    "lab-offer",
    labJob("lab-offer", "completed", {
      clientContext: { replace: "3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.jpg" },
      artifactFileName: "lab-render.webp",
      artifactPath: "/lab/lab-render.webp",
    }),
  );
}

const LAB_CATALOG = {
  backend: "carpe-diem",
  priceMultiplier: 0.55,
  models: [
    {
      id: "gpt-image-2-5-flare",
      name: "GPT Image 2.5 Flare",
      mediaType: "image",
      offline: false,
      costCredits: 3.85,
      constraints: { aspectRatios: ["1:1", "16:9", "3:2", "2:3", "9:16"] },
    },
    {
      id: "z-image-turbo",
      name: "Z Image Turbo",
      mediaType: "image",
      offline: false,
      costCredits: 0.55,
    },
    {
      id: "llama-3.2-3b",
      name: "Llama 3.2 3B",
      mediaType: "text",
      offline: false,
      privacy: "private",
    },
  ],
};

// The prompt llama-3.2-3b wrote from the passage below in the trial.
const LAB_DRAFT =
  "Une peinture à l'huile sur toile, réalisée dans un style impressionniste, représente un phare de pointe, entouré d'une galerie, avec un bateau à voile à l'horizon. La lanterne du phare est peinte en rouge et brille dans la brume matinale qui monte de la baie.";

async function illustrationCommand(cmd: string, args: Record<string, unknown>) {
  if (cmd === "carpe_diem_media_catalog") return LAB_CATALOG;
  if (cmd === "carpe_diem_media_request") {
    await new Promise((r) => setTimeout(r, 1400));
    return { status: 200, ok: true, json: { choices: [{ message: { content: LAB_DRAFT } }] } };
  }
  if (cmd === "media_job_list") return [...jobs.values()];
  if (cmd === "media_job_dismiss") {
    jobs.delete(String(args.id));
    return null;
  }
  if (cmd === "media_job_queue") {
    const request = args.request as Record<string, unknown>;
    const id = String(request.jobId);
    const job = labJob(id, "queued", {
      model: request.model,
      prompt: request.prompt,
      clientContext: request.clientContext,
      createdAt: new Date().toISOString(),
    });
    jobs.set(id, job);
    setTimeout(() => setJob({ ...job, status: "processing" }), 800);
    if (outcome === "fail") {
      setTimeout(
        () => setJob({ ...job, status: "failed", error: "Payment required", errorStatus: 402 }),
        2500,
      );
    } else if (outcome !== "slow") {
      setTimeout(
        () =>
          setJob({
            ...job,
            status: "completed",
            artifactFileName: "lab-render.webp",
            artifactPath: "/lab/lab-render.webp",
          }),
        5000,
      );
    }
    return job;
  }
  if (cmd === "note_asset_import_artifact" && args.fileName === "lab-render.webp") {
    return { id: LAB_RENDER, width: 560, height: 315 };
  }
  // The gallery's own index: nothing to keep in a lab.
  if (cmd.startsWith("studio_") || cmd.startsWith("artifact")) return null;
  return UNHANDLED;
}

const C3_SEED: Record<string, string> = {
  wait: "Réunion du chantier, jeudi matin.\n\n![](note-job:lab-wait)",
  fail: "Réunion du chantier, jeudi matin.\n\n![](note-job:lab-fail)",
  elsewhere: "Réunion du chantier, jeudi matin.\n\n![](note-job:lab-elsewhere)",
  offer:
    "Le phare, avant les travaux.\n\n![Le phare](note-asset:3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.jpg){width=60%}",
  passage:
    "Réunion du chantier, jeudi matin. Le phare de la pointe est enfin dégagé de ses échafaudages ; la lanterne a été repeinte en rouge et la brume du matin montait de la baie pendant qu'on faisait le tour de la galerie.\n\nSuite de la note.",
};

const SEED_FULL = [
  "# Séance avec Sébastien Lopez des TPG",
  "",
  "Pour la modification de l'armoire au carrefour Vernier. Du texte avec du **gras**, de l'*italique*, du `code`, un [lien](https://example.com) et du ==surligné==.",
  "",
  "## Gestion des réseaux",
  "",
  "- TPG : Sébastien Lopez, Asmir Zeneli",
  "  - Sous-point imbriqué",
  "- Swisscom : Thierry Jungo",
  "",
  "### À faire",
  "",
  "- [x] Envoyer les PDF via wetransfert",
  "- [ ] Prévenir Sébastien de la date d'intervention",
  "  - [ ] confirmer avec son électricien",
  "- [ ] Refaire le FIA quand les plans sont envoyés",
  "",
  "1. Première étape",
  "2. Deuxième étape",
  "",
  "> Voir avec Loïc, qui paye pour l'armoire.",
  "",
  "---",
  "",
  "```sh",
  "curl -s https://example.com | jq .",
  "```",
  "",
  "<!-- pagebreak -->",
  "",
  "## Repérage",
  "",
  "[[toc]]",
  "",
  "![Le carrefour Vernier au coucher du soleil](note-asset:3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.jpg){width=80%}",
  "",
  "> [!TIP]",
  "> Passer par l'entrée nord : le portail est ouvert jusqu'à 18 h.",
  "",
  "> [!WARNING]",
  "> L'armoire n'est pas à nous. Rien ne se déplace sans l'accord des TPG.",
  "",
  ":::columns",
  ":::column",
  "### Ce qui est prêt",
  "",
  "- Plans d'exécution",
  "- Devis de l'électricien",
  ":::",
  ":::column",
  "### Ce qui manque",
  "",
  "- [ ] Date d'intervention",
  "- [ ] Accord de Swisscom",
  ":::",
  ":::",
  "",
  "<details>",
  "<summary>Compte rendu complet</summary>",
  "",
  "La séance a duré une heure. Les points ci-dessus en sont le résumé.",
  "",
  "</details>",
  "",
  "<https://www.tpg.ch/fr/travaux>",
  "",
  "![Photo prise depuis le téléphone](note-asset:a1b2c3d4-e5f6-5789-8abc-def012345678.jpg){width=50%}",
].join("\n");

// C4b: the page view. `?page=on` turns it on, `&paper=a4|letter`, `&zoom=fit|actual`,
// `&c4b=long` a note several pages long, with a table and a list across breaks.
const PARAGRAPH =
  "Le phare de la pointe est enfin dégagé de ses échafaudages ; la lanterne a été repeinte en rouge et la brume du matin montait de la baie pendant qu'on faisait le tour de la galerie. Les gardiens ont relevé trois fissures sur la façade ouest, à reprendre avant l'hiver.";
const SEED_LONG = [
  "# Visite du chantier",
  "",
  ...Array.from({ length: 6 }, (_, index) => [`Point ${index + 1}. ${PARAGRAPH}`, ""]).flat(),
  "## Relevé des fissures",
  "",
  "| Façade | Fissure | Longueur | Reprise |",
  "| --- | --- | --- | --- |",
  ...Array.from({ length: 14 }, (_, index) => [
    `| ${["Ouest", "Nord", "Est", "Sud"][index % 4]} | F${index + 1} | ${12 + index * 3} cm | ${index % 2 ? "Hiver" : "Printemps"} |`,
  ]).flat(),
  "",
  ...Array.from({ length: 4 }, (_, index) => [`Suite ${index + 1}. ${PARAGRAPH}`, ""]).flat(),
  "### À faire avant la prochaine visite",
  "",
  ...Array.from({ length: 12 }, (_, index) => [
    `- Tâche ${index + 1} : vérifier la jointure du panneau ${index + 1} et noter l'état.`,
  ]).flat(),
  "",
  "```sh",
  ...Array.from(
    { length: 6 },
    (_, index) => `relevé --facade ouest --fissure F${index + 1} --photo`,
  ),
  "```",
  "",
  "<!-- pagebreak -->",
  "",
  "## Annexe",
  "",
  "![Le carrefour Vernier au coucher du soleil](note-asset:3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.jpg){width=80%}",
  "",
  PARAGRAPH,
].join("\n");

if (params.get("page") === "on") setPageView(true);
const paperParam = params.get("paper");
if (paperParam === "a4" || paperParam === "letter") setPaperPreference(paperParam);
const zoomParam = params.get("zoom");
if (zoomParam === "fit" || zoomParam === "actual") setPageZoom(zoomParam);

// `?md=` loads a note from the dev server, e.g. the PDF writer's sample note,
// to set the page view beside the file it printed.
const mdParam = params.get("md");
const LOADED = mdParam ? await (await fetch(mdParam)).text() : null;

const SEED =
  LOADED ??
  (params.get("c4b") === "long" ? SEED_LONG : null) ??
  ((scene && C3_SEED[scene]) || SEED_FULL);

function Lab() {
  const [markdown, setMarkdown] = useState(SEED);
  const [saved, setSaved] = useState(SEED);
  const [reading, setReading] = useState(params.get("read") === "1");
  return (
    <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", height: "100vh" }}>
      <div style={{ padding: "32px 72px", overflow: "auto" }}>
        <div style={{ display: "flex", gap: 8, alignItems: "center", marginBottom: 16 }}>
          <button type="button" onClick={() => setReading((on) => !on)}>
            {reading ? "Back to writing" : "Read"}
          </button>
          <WordProcessorToggle reading={reading} />
          <PageViewToggle />
        </div>
        <div className="note-body-stack" data-reading={reading || undefined}>
          <NotePreview
            noteId="lab"
            markdown={markdown}
            editable={!reading}
            pageTitle={params.get("title") ?? "Visite du chantier, jeudi"}
            onChange={(_id, next) => {
              setSaved(next);
              setMarkdown(next);
            }}
          />
        </div>
      </div>
      <pre
        style={{
          margin: 0,
          padding: "32px 40px",
          overflow: "auto",
          borderLeft: "1px solid var(--border)",
          background: "var(--card)",
          font: "12px/1.6 ui-monospace, monospace",
          whiteSpace: "pre-wrap",
        }}
      >
        {saved}
      </pre>
    </div>
  );
}

observeNoteIllustrations();
// The theme the app would apply, from `os-june:theme` or the system's.
initTheme();
// `?shell=phone&mobile=1`: the phone's own note screen, in its shell, with
// its sheets (C5). `&seed=blocks` a note with every block a phone shows.
if (params.get("shell") === "phone") {
  const { PhoneLab } = await import("./note-lab-phone");
  createRoot(document.getElementById("root") as HTMLElement).render(
    <PhoneLab seed={params.get("seed") === "blocks" ? null : SEED} />,
  );
} else {
  createRoot(document.getElementById("root") as HTMLElement).render(<Lab />);
}
