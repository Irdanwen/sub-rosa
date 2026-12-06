// The home's request box (ADR-0170): write, Generate, and the picture lands
// in a project, shown here with the project's name. Two gestures for a first
// image. It draws the desks' own dock and makes the picture with the Image
// desk's calls; what it adds is where the picture is filed.

import { IconCrossSmall } from "central-icons/IconCrossSmall";
import { IconPaperclip1 } from "central-icons/IconPaperclip1";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { friendlyErrorMessage } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { saveArtifactFromBase64 } from "../../../lib/studio/artifacts";
import {
  defaultEditModel,
  defaultImageModel,
  estimateCostCredits,
  imageEditModels,
  imageGenerationModels,
  PREFERRED_IMAGE_MODELS,
  rememberImageModel,
} from "../../../lib/studio/catalog";
import { MediaError } from "../../../lib/studio/client";
import { prepareEditReference } from "../../../lib/studio/downscale";
import { editImage } from "../../../lib/studio/edit-image";
import { generateImages, queueIntoProject } from "../../../lib/studio/generate-image";
import { beginRenders } from "../../../lib/studio/media-jobs-live";
import { modelSubtitle } from "../../../lib/studio/model-subtitle";
import { listProjects, type ProjectSummary } from "../../../lib/studio/projects";
import { requestRetouch } from "../../../lib/studio/retouch/jobs";
import type { MediaCatalog, StudioArtifact } from "../../../lib/studio/types";
import { Dock, DockComposer, type DockBlocker } from "../stage/Dock";
import { DockSelectChip } from "../stage/DockChip";
import { ModelPickerChip } from "../stage/ModelPicker";
import type { StudioPlace } from "../studio-place";
import {
  defaultTarget,
  dropUnusedProject,
  effectiveQuality,
  fileIntoProject,
  homeImageBody,
  NEW_PROJECT,
  offeredProjects,
  projectResolver,
  qualityOptions,
  readLastProject,
} from "./home-request";

const ATTACHABLE = "image/png,image/jpeg,image/webp";

interface Landed {
  artifact: StudioArtifact;
  src: string;
  /** Where it was filed; absent when filing failed and it is in the gallery only. */
  project?: { id: string; name: string };
}

export function HomeRequest({
  catalog,
  catalogLoading,
  catalogError,
  onRetryCatalog,
  onOpen,
}: {
  catalog: MediaCatalog | undefined;
  catalogLoading: boolean;
  catalogError?: string;
  onRetryCatalog: () => void;
  onOpen: (place: StudioPlace) => void;
}) {
  const generateModels = useMemo(
    () => (catalog ? imageGenerationModels(catalog).filter((entry) => !entry.offline) : []),
    [catalog],
  );
  const editModels = useMemo(
    () => (catalog ? imageEditModels(catalog).filter((entry) => !entry.offline) : []),
    [catalog],
  );
  const [modelId, setModelId] = useState("");
  const [editModelId, setEditModelId] = useState("");
  // The catalog arrives after the first render: the default follows it.
  useEffect(() => {
    if (!catalog) return;
    setModelId((current) => current || (defaultImageModel(catalog)?.id ?? ""));
    setEditModelId((current) => current || (defaultEditModel(catalog)?.id ?? ""));
  }, [catalog]);
  const recommendedId = PREFERRED_IMAGE_MODELS.find((id) =>
    generateModels.some((entry) => entry.id === id),
  );

  const [prompt, setPrompt] = useState("");
  const [quality, setQuality] = useState("");
  const [attachment, setAttachment] = useState<{ dataUrl: string; name: string }>();
  const [attaching, setAttaching] = useState(false);
  const fileRef = useRef<HTMLInputElement>(null);

  const editing = Boolean(attachment);
  const model = editing
    ? editModels.find((entry) => entry.id === editModelId)
    : generateModels.find((entry) => entry.id === modelId);
  // An edit keeps the picture's own size: quality is a generation setting.
  const qualities = editing ? [] : qualityOptions(model);
  const chosenQuality = editing ? "" : effectiveQuality(model, quality);
  const cost =
    model && catalog
      ? estimateCostCredits(model, { multiplier: catalog.priceMultiplier })
      : undefined;

  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  const [target, setTarget] = useState(NEW_PROJECT);
  useEffect(() => {
    let cancelled = false;
    void listProjects()
      .then((listed) => {
        if (cancelled) return;
        const offered = offeredProjects(listed);
        setProjects(offered);
        setTarget(defaultTarget(offered, readLastProject()));
      })
      .catch(() => {
        // Without the list the box still files into a new project.
      });
    return () => {
      cancelled = true;
    };
  }, []);
  const targetName = (id: string) =>
    id === NEW_PROJECT
      ? t("New project")
      : (projects.find((project) => project.id === id)?.name ?? t("Untitled project"));

  // Read when the render returns: a project chosen meanwhile is kept.
  const targetNow = useRef(target);
  targetNow.current = target;
  /** Where the render in flight goes: fixed when Generate is pressed. */
  const [sendingTo, setSendingTo] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const [landed, setLanded] = useState<Landed>();

  const attach = async (file: File | undefined) => {
    if (!file) return;
    setAttaching(true);
    setError(undefined);
    try {
      const dataUrl = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result));
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(file);
      });
      setAttachment({ dataUrl: await prepareEditReference(dataUrl), name: file.name });
    } catch (cause) {
      setError(friendlyErrorMessage(cause, t("The image could not be attached.")));
    } finally {
      setAttaching(false);
    }
  };

  const send = useCallback(async () => {
    const text = prompt.trim();
    if (!model || !text || busy) return;
    const sentTo = target;
    setSendingTo(sentTo);
    setBusy(true);
    setError(undefined);
    setLanded(undefined);
    // Counted outside this component: leaving the home mid-render must not
    // take the render off the bar while it is still on its way.
    const release = beginRenders();
    const destination = projectResolver(sentTo, projects);
    // A project that cannot be made costs the queued render its filing, not
    // the render: it lands in the gallery, and the filing below says so.
    const queuedInto = async () => {
      try {
        return (await destination.resolve()).id;
      } catch {
        return undefined;
      }
    };
    let artifact: StudioArtifact;
    let base64: string;
    try {
      if (attachment) {
        base64 = await editImage(model.id, text, attachment.dataUrl, queuedInto);
      } else {
        const images = await generateImages(
          model.id,
          homeImageBody(model, text, chosenQuality),
          undefined,
          queueIntoProject(queuedInto),
        );
        if (!images[0]) throw new MediaError("The backend returned no image.", { status: 200 });
        base64 = images[0];
      }
      artifact = await saveArtifactFromBase64(base64, "png", {
        kind: "image",
        model: model.id,
        prompt: text,
      });
    } catch (cause) {
      // Nothing was made, so nothing is filed, and a project made for the
      // queue goes away again.
      await dropUnusedProject(destination.made());
      setError(friendlyErrorMessage(cause, t("The generation failed.")));
      setSendingTo(undefined);
      setBusy(false);
      release();
      return;
    }
    let project: Landed["project"];
    try {
      const filed = await fileIntoProject(artifact.id, await destination.resolve());
      project = filed;
      // The next picture follows into the same project, unless another one
      // was chosen while this one was being made.
      if (targetNow.current === sentTo) setTarget(filed.id);
      const listed = await listProjects().catch(() => undefined);
      setProjects((current) => {
        if (listed) return offeredProjects(listed);
        if (current.some((entry) => entry.id === filed.id)) return current;
        const now = new Date().toISOString();
        return [{ ...filed, archived: false, revision: 1, updatedAt: now }, ...current];
      });
    } catch {
      await dropUnusedProject(destination.made());
      project = undefined;
    }
    setLanded({ artifact, src: `data:image/png;base64,${base64}`, project });
    setPrompt("");
    setAttachment(undefined);
    setSendingTo(undefined);
    setBusy(false);
    release();
  }, [prompt, model, busy, attachment, chosenQuality, target, projects]);

  // One live region, always there, so a reader hears the render start and land.
  const announcement = busy
    ? t("Making your image. It will land in {project}.", {
        project:
          sendingTo === undefined || sendingTo === NEW_PROJECT
            ? t("Untitled project")
            : targetName(sendingTo),
      })
    : landed
      ? landed.project
        ? t("In {project}", { project: landed.project.name })
        : t("Saved in the gallery. It could not be added to a project.")
      : "";

  const blocker: DockBlocker | undefined = busy
    ? undefined
    : catalogLoading
      ? { text: t("Loading models") }
      : catalogError || !catalog
        ? {
            text: catalogError ?? t("The model catalog did not respond. Try again in a moment."),
            actions: [{ label: t("Try again"), onAction: onRetryCatalog }],
          }
        : !model
          ? { text: t("Choose an image model first.") }
          : !prompt.trim()
            ? {
                text: editing
                  ? t("Say what should change in the attached image, then Generate.")
                  : t("Describe the image, then Generate."),
              }
            : undefined;

  const entries = (editing ? editModels : generateModels).map((entry) => ({
    id: entry.id,
    name: entry.name,
    subtitle: modelSubtitle(entry),
    tags: !editing && entry.id === recommendedId ? [{ label: t("Recommended") }] : undefined,
  }));

  return (
    <section className="stage studio-home-request" aria-label={t("Make something")}>
      <Dock>
        <DockComposer
          value={prompt}
          onChange={setPrompt}
          maxLength={model?.constraints?.promptCharacterLimit}
          placeholder={
            editing ? t("Say what should change in this image") : t("Describe what you want to see")
          }
          ariaLabel={t("What to make")}
          cost={cost}
          canSend={Boolean(model && prompt.trim())}
          busy={busy}
          onSend={() => void send()}
          sendLabel={t("Generate")}
          blocker={blocker}
          tools={
            <>
              <button
                type="button"
                className="stage-chip studio-home-attach"
                aria-label={t("Attach an image to change")}
                title={t("Attach an image to change")}
                disabled={attaching || busy}
                onClick={() => fileRef.current?.click()}
              >
                <IconPaperclip1 size={16} aria-hidden />
              </button>
              <input
                ref={fileRef}
                type="file"
                accept={ATTACHABLE}
                hidden
                onChange={(event) => {
                  void attach(event.target.files?.[0]);
                  event.target.value = "";
                }}
              />
              {entries.length > 0 ? (
                <ModelPickerChip
                  label={editing ? t("Edit model") : t("Image model")}
                  selectedId={model?.id ?? ""}
                  pinnedId={editing ? undefined : recommendedId}
                  entries={entries}
                  onSelect={(id) => {
                    if (editing) {
                      setEditModelId(id);
                    } else {
                      setModelId(id);
                      rememberImageModel(id);
                    }
                  }}
                />
              ) : null}
              {qualities.length > 0 ? (
                <DockSelectChip
                  label={t("Quality")}
                  value={chosenQuality}
                  options={qualities}
                  onChange={setQuality}
                />
              ) : null}
              <DockSelectChip
                label={t("Project")}
                value={target}
                options={[NEW_PROJECT, ...projects.map((project) => project.id)]}
                onChange={setTarget}
                format={targetName}
              />
            </>
          }
        >
          {attachment ? (
            <div className="studio-home-attachment">
              <img src={attachment.dataUrl} alt={t("Attached image")} />
              <span className="studio-home-attachment-name">{attachment.name}</span>
              <button
                type="button"
                className="studio-home-attachment-remove"
                aria-label={t("Remove the attached image")}
                title={t("Remove the attached image")}
                disabled={busy}
                onClick={() => setAttachment(undefined)}
              >
                <IconCrossSmall size={16} aria-hidden />
              </button>
            </div>
          ) : null}
          {busy ? (
            <p className="studio-home-status" aria-hidden="true">
              {announcement}
            </p>
          ) : null}
          {error ? (
            <p className="studio-home-error" role="alert">
              {error}
            </p>
          ) : null}
        </DockComposer>
      </Dock>
      <p className="studio-home-announce" aria-live="polite">
        {announcement}
      </p>
      {landed ? (
        <article className="studio-home-landed">
          <img src={landed.src} alt={landed.artifact.prompt || t("Your image")} />
          <div className="studio-home-landed-body">
            <p className="studio-home-landed-where">
              {landed.project
                ? t("In {project}", { project: landed.project.name })
                : t("Saved in the gallery. It could not be added to a project.")}
            </p>
            <div className="studio-home-landed-actions">
              {landed.project ? (
                <button
                  type="button"
                  className="studio-home-landed-action"
                  onClick={() => {
                    // This project, by its id: not whichever was opened last.
                    if (landed.project)
                      onOpen({ place: "project", projectId: landed.project.id, mode: "image" });
                  }}
                >
                  {t("Open the project")}
                </button>
              ) : (
                <button
                  type="button"
                  className="studio-home-landed-action"
                  onClick={() => onOpen({ place: "gallery" })}
                >
                  {t("Open the gallery")}
                </button>
              )}
              <button
                type="button"
                className="studio-home-landed-action"
                onClick={() => requestRetouch(landed.artifact.id)}
              >
                {t("Retouch")}
              </button>
            </div>
          </div>
        </article>
      ) : null}
    </section>
  );
}
