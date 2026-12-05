// The phone's note screen on the note lab's fake bridge (C5): the real
// NoteDetailScreen, in `.mobile-shell`, with the sheets main.tsx loads for
// the phone. Open it at a phone's size with `?shell=phone&mobile=1`.
import "../styles/states.css";
import "../styles/carpe-diem.css";
import "../styles/council.css";
import "../styles/mobile.css";
import "../styles/preferences.css";
import { useState } from "react";
import { NoteDetailScreen } from "../components/mobile/screens/NoteDetailScreen";
import type { NoteDto } from "../lib/tauri";
import { initTheme } from "../lib/theme";

document.documentElement.dataset.shell = "mobile";
// The theme the app would apply, from `os-june:theme` or the system's.
initTheme();

/** Every block a phone shows, a table wider than the screen among them. */
export const PHONE_SEED = [
  "Le tour du chantier avec **Sébastien**, côté nord.",
  "",
  "[[toc]]",
  "",
  "## Ce qu'on a vu",
  "",
  "![Le carrefour Vernier au coucher du soleil](note-asset:3f2b8c1e-7a4d-5e6f-9a0b-1c2d3e4f5a6b.jpg){width=80%}",
  "",
  "> [!TIP]",
  "> Passer par l'entrée nord : le portail est ouvert jusqu'à 18 h.",
  "",
  "> [!WARNING]",
  "> La tranchée n'est pas balisée côté route.",
  "",
  "<details>",
  "<summary>Compte rendu complet</summary>",
  "",
  "La séance a duré une heure. Les points ci-dessus en sont le résumé.",
  "",
  "</details>",
  "",
  ":::columns",
  ":::column",
  "### Ce qui est fait",
  "",
  "- [x] Plans envoyés",
  ":::",
  ":::column",
  "### Ce qui manque",
  "",
  "- [ ] Accord de Swisscom",
  ":::",
  ":::",
  "",
  "## Relevé",
  "",
  "| Façade | Fissure | Longueur | Reprise | Responsable | Remarque |",
  "| --- | --- | ---: | --- | --- | --- |",
  "| Ouest | F1 | 12 cm | Printemps | Sébastien Lopez | Sous la gouttière |",
  "| Nord | F2 | 15 cm | Hiver | Asmir Zeneli | Derrière l'armoire |",
  "| Est | F3 | 18 cm | Printemps | Thierry Jungo | À photographier |",
  "",
  "<!-- pagebreak -->",
  "",
  "## Liens",
  "",
  "<https://www.tpg.ch/fr/travaux>",
  "",
  "Dernière ligne de la note.",
].join("\n");

const NOW = new Date().toISOString();

export function PhoneLab({ seed }: { seed: string | null }) {
  const [markdown, setMarkdown] = useState(seed ?? PHONE_SEED);
  const [title, setTitle] = useState("Visite du chantier");
  const note: NoteDto = {
    id: "lab",
    title,
    preview: "",
    processingStatus: "draft",
    folderIds: [],
    createdAt: NOW,
    updatedAt: NOW,
    editedContent: markdown,
  };
  // What the note would write, for a script to read back.
  (window as unknown as { __labSaved?: string }).__labSaved = markdown;
  return (
    <div className="mobile-shell">
      <NoteDetailScreen
        note={note}
        folders={[]}
        recordingDisabled={false}
        liveTranscript={[]}
        microphoneBlocked={false}
        onBack={() => undefined}
        onTitleChange={setTitle}
        onContentChange={(_id, next) => setMarkdown(next)}
        onStartRecording={() => undefined}
        onPauseRecording={() => undefined}
        onResumeRecording={() => undefined}
        onFinishRecording={() => undefined}
        onRetry={() => undefined}
        onDelete={() => undefined}
        onRecoverRecording={() => undefined}
        onDiscardRecording={() => undefined}
        onAssignFolder={() => undefined}
        onRemoveFolder={() => undefined}
        onCreateAndAssignFolder={() => undefined}
        onMoveToFolder={() => undefined}
        onTabChange={() => undefined}
      />
    </div>
  );
}
