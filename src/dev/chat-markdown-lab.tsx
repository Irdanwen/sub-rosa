/** Scratch bench for the chat's markdown engine (ADR-0179), with no Tauri
 * bridge and no sidecar. Not shipped: `chat-markdown-lab.html` is not a build
 * input. `?theme=dark`, `?width=390` (a phone column), `?view=compare&case=a,b`
 * (the former desktop and mobile engines beside the new one, on corpus cases). */
import { createRoot } from "react-dom/client";
import { ChatMarkdown } from "../components/chat-markdown/ChatMarkdown";
import { SimpleMarkdown } from "../lib/simple-markdown";
import { CORPUS } from "../test/fixtures/chat-markdown-corpus";
import { LegacyDesktopMarkdown } from "../test/fixtures/legacy-desktop-markdown";
import "../styles/app.css";
import "../styles/mobile.css";

// Just enough bridge for a copy button and a link to do nothing loudly.
(window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
  transformCallback: () => 0,
  async invoke(cmd: string) {
    document.body.dataset.lastInvoke = cmd;
    return undefined;
  },
};

const params = new URLSearchParams(window.location.search);
document.documentElement.dataset.theme = params.get("theme") === "dark" ? "dark" : "light";
const width = Number(params.get("width") ?? "720");

const SAMPLE = [
  "## Résiliation de l'abonnement",
  "",
  "Voici ce que j'ai trouvé, puis la lettre prête à envoyer. Le contrat est dans `/Users/morgan/Documents/Contrats/box-internet-2024.pdf`.",
  "",
  "3. Le préavis est d'**un mois** à compter de la réception.",
  "4. La box doit être rendue sous *trente jours*.",
  "5. Les frais de résiliation sont de ~~49 €~~ 0 € depuis la loi Chatel.",
  "",
  "> Conseil : envoyez la lettre en recommandé avec accusé de réception.",
  "",
  "| Opérateur | Préavis | Frais | Restitution du matériel | Remarque |",
  "|:--|:-:|--:|:--|:--|",
  "| Alpha | 10 jours | 0 € | 30 jours | en ligne depuis l'espace client, sans courrier |",
  "| Beta | 1 mois | 49 € | 15 jours | courrier recommandé obligatoire, avec le numéro de ligne |",
  "",
  "```subrosa:document Lettre de résiliation",
  "Madame, Monsieur,",
  "",
  "Je vous prie de bien vouloir **résilier** mon abonnement n° 0123456789.",
  "",
  "Cordialement,",
  "Morgan",
  "```",
  "",
  "Pour vérifier la date limite :",
  "",
  "~~~python",
  "from datetime import date, timedelta",
  "print(date.today() + timedelta(days=30))",
  "~~~",
  "",
  '```subrosa:links {"title":"Sources","links":[{"title":"Résilier un abonnement internet","url":"https://www.service-public.fr/particuliers/vosdroits/F10485"},{"title":"Loi Chatel","url":"https://www.legifrance.gouv.fr/"}]}',
  "```",
  "",
  "- [x] Lettre rédigée",
  "- [ ] Envoi en recommandé",
  "",
  "Plus de détails sur [la page officielle](https://www.service-public.fr) et dans la note[^1].",
  "",
  "[^1]: Vérifiée le 5 décembre.",
].join("\n");

function Sample() {
  return (
    <main className="lab-column" style={{ maxWidth: width }}>
      <div style={{ fontSize: "var(--fs-lg)" }}>
        <ChatMarkdown
          markdown={SAMPLE}
          repairProse
          onSaveDocument={(saved) => {
            document.body.dataset.saved = saved.title;
          }}
        />
      </div>
    </main>
  );
}

function Compare() {
  const wanted = (params.get("case") ?? "").split(",").filter(Boolean);
  const cases = CORPUS.filter((entry) => wanted.length === 0 || wanted.includes(entry.id));
  return (
    <main style={{ display: "grid", gap: 24 }}>
      {cases.map((entry) => (
        <section key={entry.id}>
          <h1 style={{ fontSize: "var(--fs-sm)", color: "var(--muted-foreground)" }}>{entry.id}</h1>
          <div style={{ display: "grid", gridTemplateColumns: "repeat(3, 1fr)", gap: 16 }}>
            {[
              ["Former desktop", <LegacyDesktopMarkdown key="d" markdown={entry.markdown} />],
              ["Former mobile", <SimpleMarkdown key="m" text={entry.markdown} />],
              ["New", <ChatMarkdown key="n" markdown={entry.markdown} />],
            ].map(([label, view]) => (
              <figure key={label as string} style={{ margin: 0, minWidth: 0 }}>
                <figcaption style={{ fontSize: "var(--fs-xs)", color: "var(--muted-foreground)" }}>
                  {label}
                </figcaption>
                <div
                  style={{
                    border: "1px solid var(--border)",
                    borderRadius: 8,
                    padding: 12,
                    fontSize: "var(--fs-md)",
                  }}
                >
                  {view}
                </div>
              </figure>
            ))}
          </div>
        </section>
      ))}
    </main>
  );
}

const root = document.getElementById("root");
if (root) {
  document.documentElement.style.background = "var(--background)";
  document.body.style.padding = "24px";
  createRoot(root).render(params.get("view") === "compare" ? <Compare /> : <Sample />);
}
