// "Add" on the timeline's tool row: what the montage can take in besides a
// file dragged from the media. A film's selected takes and its music cues
// (they used to be the film's Montage section), a film an app produced (what
// Assemble could reopen), and any file of the gallery, filed into the project
// on the way. Each is one change of the cut, undone at once.

import { IconChevronDownSmall } from "central-icons/IconChevronDownSmall";
import { IconPlusMedium } from "central-icons/IconPlusMedium";
import { type RefObject, useRef, useState } from "react";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { artifactSrc, listArtifacts } from "../../../lib/studio/artifacts";
import { placeProduction } from "../../../lib/studio/editor/montage";
import { appendTakes, type TakeToPlace } from "../../../lib/studio/project-montage";
import { shotSound } from "../../../lib/studio/project-production";
import type { StudioProject } from "../../../lib/studio/projects";
import { mediaSeconds } from "../../../lib/studio/reference-media";
import { projectScore } from "../../../lib/studio/score";
import { placeScore } from "../../../lib/studio/score-montage";
import type { MediaCatalog, StudioArtifact } from "../../../lib/studio/types";
import {
  listFinishedProductions,
  productionCut,
  type WorkflowRunSummary,
} from "../../../lib/studio/workflow-run";
import { Popover } from "../../ui/Popover";
import { GalleryPicker } from "../GalleryPicker";
import type { TimelineHandle } from "../ProjectTimeline";

const kindOfSound = (artifact: StudioArtifact) => (artifact.kind === "video" ? "video" : "audio");

export function TimelineAddMenu({
  project,
  artifacts,
  catalog,
  timeline,
  disabled,
  onFile,
  onNotice,
}: {
  project?: StudioProject;
  artifacts: readonly StudioArtifact[];
  catalog: MediaCatalog;
  timeline: RefObject<TimelineHandle | null>;
  disabled: boolean;
  /** Files artifacts into the project (made first when it is untitled). */
  onFile: (artifactIds: string[]) => Promise<void>;
  onNotice: (message: string) => void;
}) {
  const button = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  const [picking, setPicking] = useState(false);
  const [working, setWorking] = useState(false);
  const [productions, setProductions] = useState<WorkflowRunSummary[]>();
  const document = project?.document;
  const hasTakes = Boolean(document?.shots.some((shot) => shot.activeTakeId));
  const score = document ? projectScore(document) : undefined;
  const hasCues = Boolean(score?.cues.some((cue) => cue.activeTakeId));

  const work = async (step: (live: () => boolean) => Promise<void>) => {
    setOpen(false);
    setWorking(true);
    // What is measured for this editor is placed in it, or nowhere.
    const handle = timeline.current;
    try {
      await step(() => timeline.current === handle);
    } catch (cause) {
      onNotice(messageFromError(cause));
    } finally {
      setWorking(false);
    }
  };

  const addTakes = () =>
    work(async (live) => {
      if (!document) return;
      const selected: TakeToPlace[] = [];
      for (const shot of document.shots) {
        const artifact = artifacts.find((item) => item.id === shot.activeTakeId);
        if (!artifact) continue;
        const seconds = await mediaSeconds(artifactSrc(artifact), "video");
        if (!seconds)
          throw new Error(
            t("A selected take could not be read. Check the file before adding it to the montage."),
          );
        selected.push({
          title: shot.title,
          artifactId: artifact.id,
          seconds,
          parentId: artifact.parentId,
          parentHandoffSeconds: artifact.parentHandoffSeconds,
          transition: shot.transition,
          ...shotSound(shot, document, catalog),
        });
      }
      if (live()) timeline.current?.apply((doc) => appendTakes(doc, selected));
    });

  const placeMusic = () =>
    work(async (live) => {
      if (!document || !score) return;
      const seconds = new Map<string, number>();
      for (const cue of score.cues) {
        const take = artifacts.find((artifact) => artifact.id === cue.activeTakeId);
        if (take) seconds.set(take.id, await mediaSeconds(artifactSrc(take), "audio"));
      }
      if (!live()) return;
      let outcome: ReturnType<typeof placeScore> | undefined;
      timeline.current?.apply((doc) => {
        outcome = placeScore(doc, document.shots, score, (id) => seconds.get(id));
        return outcome.timeline;
      });
      if (!outcome) return;
      onNotice(
        outcome.unplaced.length
          ? t("{count} cues placed. Not placed, their first shot is not in the montage: {names}.", {
              count: outcome.placed,
              names: outcome.unplaced.join(", "),
            })
          : t("{count} cues placed under their shots. The music dips under the dialogue.", {
              count: outcome.placed,
            }),
      );
    });

  const openProduction = (run: WorkflowRunSummary) =>
    work(async (live) => {
      const cut = await productionCut(run.id);
      if (!cut)
        throw new Error(
          t("That production has nothing left to open. Its files may have been deleted."),
        );
      const gallery = await listArtifacts();
      const byId = new Map(gallery.map((artifact) => [artifact.id, artifact]));
      const files = new Map<string, { artifact: StudioArtifact; seconds: number }>();
      for (const id of new Set([
        ...cut.shots.map((shot) => shot.artifactId),
        ...cut.sounds.map((sound) => sound.artifactId),
      ])) {
        const artifact = byId.get(id);
        if (!artifact) continue;
        files.set(id, {
          artifact,
          seconds: await mediaSeconds(artifactSrc(artifact), kindOfSound(artifact)),
        });
      }
      if (!live()) return;
      let outcome: ReturnType<typeof placeProduction> | undefined;
      const used = [...files.values()].map((file) => file.artifact);
      timeline.current?.apply((doc) => {
        outcome = placeProduction(doc, cut, files);
        // Nothing left to place is no change, and no step to undo.
        return outcome.placed ? outcome.doc : doc;
      }, used);
      if (!outcome?.placed)
        throw new Error(t("None of that production's shots are still in your gallery."));
      await onFile(used.map((artifact) => artifact.id));
      onNotice(
        outcome.missing === 0
          ? t("{name} is in the timeline.", { name: cut.name })
          : outcome.missing === 1
            ? t("1 shot is no longer in your gallery.")
            : t("{count} shots are no longer in your gallery.", { count: outcome.missing }),
      );
    });

  return (
    <>
      <button
        ref={button}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        disabled={disabled || working}
        onClick={() => {
          setOpen(!open);
          if (!productions) void listFinishedProductions().then(setProductions);
        }}
      >
        <IconPlusMedium size={16} aria-hidden="true" />
        {working ? t("Adding...") : t("Add")}
        <IconChevronDownSmall size={14} aria-hidden="true" />
      </button>
      <Popover
        anchorRef={button}
        open={open}
        onClose={() => setOpen(false)}
        label={t("Add to the timeline")}
        className="studio-create-workflow-menu"
        role="menu"
        tone="stage"
        width={280}
      >
        <button
          type="button"
          role="menuitem"
          className="studio-create-workflow-item"
          onClick={() => {
            setOpen(false);
            setPicking(true);
          }}
        >
          <span className="studio-create-workflow-label">{t("From the gallery...")}</span>
          <span className="studio-create-workflow-hint">
            {t("Any picture, clip or sound, added to this project")}
          </span>
        </button>
        {hasTakes ? (
          <button
            type="button"
            role="menuitem"
            className="studio-create-workflow-item"
            onClick={() => void addTakes()}
          >
            <span className="studio-create-workflow-label">{t("Append selected takes")}</span>
            <span className="studio-create-workflow-hint">
              {t("One take per shot, in the order of the shots")}
            </span>
          </button>
        ) : null}
        {hasCues ? (
          <button
            type="button"
            role="menuitem"
            className="studio-create-workflow-item"
            onClick={() => void placeMusic()}
          >
            <span className="studio-create-workflow-label">{t("Place the music")}</span>
            <span className="studio-create-workflow-hint">
              {t("Each cue under its first shot")}
            </span>
          </button>
        ) : null}
        {productions?.map((run) => (
          <button
            key={run.id}
            type="button"
            role="menuitem"
            className="studio-create-workflow-item"
            onClick={() => void openProduction(run)}
          >
            <span className="studio-create-workflow-label">
              {run.name || t("Untitled production")}
            </span>
            <span className="studio-create-workflow-hint">
              {t("A film you made: its shots and its sound")}
            </span>
          </button>
        ))}
      </Popover>
      {picking ? (
        <GalleryPicker
          title={t("From the gallery")}
          description={t("Pick a picture, a clip or a sound. It is added to this project.")}
          kinds={["video", "image", "music", "speech", "sfx"]}
          resolveData={false}
          offerBible={false}
          onClose={() => setPicking(false)}
          onPick={(_, artifact) => {
            setPicking(false);
            void work(async () => {
              await timeline.current?.add([artifact]);
              await onFile([artifact.id]);
            });
          }}
        />
      ) : null}
    </>
  );
}
