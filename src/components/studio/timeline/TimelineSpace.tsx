// A project's timeline (ADR-0170): the same head as its creation space, then
// the montage editor with the project's media in its left column. One click
// from Create, and the only place a project's cut is edited: the film's
// Montage section and the old Assemble surface both lead here.
//
// Writes go through one TimelineStore, so filing a file into the project
// (which takes a revision) never turns the next save of the cut into a
// conflict. An untitled timeline is a project not made yet: its first edit
// makes "Untitled project", never the opening.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { messageFromError } from "../../../lib/errors";
import { t } from "../../../lib/i18n";
import { artifactSrc, listArtifacts } from "../../../lib/studio/artifacts";
import type { ChainShot } from "../../../lib/studio/chain";
import { STUDIO_MEDIA_CHANGED_EVENT } from "../../../lib/studio/creation-place";
import { createEditorDocument, type EditorDocument } from "../../../lib/studio/editor/document";
import { STUDIO_IMAGE_RECOVERED_EVENT } from "../../../lib/studio/image-job-recovery";
import { assetKindOf, importAssetFile } from "../../../lib/studio/import-asset";
import { appendTakes } from "../../../lib/studio/project-montage";
import {
  getProject,
  LAST_PROJECT_KEY,
  montageArtifacts,
  newProject,
  projectDocumentFits,
  type StudioProject,
  saveProject,
} from "../../../lib/studio/projects";
import { mediaSeconds } from "../../../lib/studio/reference-media";
import { TimelineStore } from "../../../lib/studio/timeline-store";
import type { MediaCatalog, StudioArtifact } from "../../../lib/studio/types";
import { ProjectSpaceHeader } from "../create/ProjectSpaceHeader";
import { fileIntoProject } from "../home/home-request";
import { ProjectTimeline, type TimelineHandle } from "../ProjectTimeline";
import { StudioGalleryDesktop } from "../StudioGalleryDesktop";
import type { CreateMode, StudioPlace } from "../studio-place";
import { TimelineAddMenu } from "./TimelineAddMenu";
import "../create/create.css";
import "./timeline-space.css";

function remember(projectId: string) {
  try {
    window.localStorage.setItem(LAST_PROJECT_KEY, projectId);
  } catch {
    // Remembering the project is a nicety.
  }
}

export function TimelineSpace({
  projectId,
  mode,
  catalog,
  onPlace,
  pendingCuts,
  onPendingCutsApplied,
}: {
  projectId?: string;
  /** The creation panel's mode, kept for the way back to Create. */
  mode: CreateMode;
  catalog: MediaCatalog;
  onPlace: (place: StudioPlace) => void;
  /** A chain of shots handed over by the video desk, appended once. */
  pendingCuts?: ChainShot[];
  onPendingCutsApplied?: () => void;
}) {
  const [project, setProject] = useState<StudioProject>();
  const [draft, setDraft] = useState<EditorDocument>(createEditorDocument);
  const [state, setState] = useState<"loading" | "ready" | "failed">(
    projectId ? "loading" : "ready",
  );
  const [gallery, setGallery] = useState<StudioArtifact[]>([]);
  const [notice, setNotice] = useState("");
  const [exporting, setExporting] = useState(false);
  // The editor's history belongs to the project opened; an untitled
  // timeline made into a project by its first edit keeps it.
  // Add, Review and Export sit in the project's head, the room's thin bar.
  const [actions, setActions] = useState<HTMLElement | null>(null);
  const [session, setSession] = useState(projectId ?? "untitled");
  const exportingRef = useRef(false);
  const store = useRef<TimelineStore>();
  const timeline = useRef<TimelineHandle>(null);
  const draftRef = useRef(draft);
  draftRef.current = draft;

  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const go = useCallback(
    (place: StudioPlace) => {
      if (mounted.current) onPlace(place);
    },
    [onPlace],
  );

  const making = useRef<Promise<TimelineStore> | undefined>(undefined);
  const adopt = useCallback((stored: StudioProject) => {
    // Nothing on the native side insists on a montage: a document written
    // without one opens on an empty cut rather than failing.
    const found = Array.isArray(stored.document.timeline?.clips)
      ? stored
      : { ...stored, document: { ...stored.document, timeline: createEditorDocument() } };
    const next = new TimelineStore(found, fileIntoProject);
    store.current = next;
    setProject(next.current);
    next.subscribe((latest) => {
      if (store.current === next) setProject(latest);
    });
    remember(stored.id);
    return next;
  }, []);

  // The project named by the place; a missing or archived one leaves an
  // untitled timeline in its place, as the creation space does.
  useEffect(() => {
    if (!projectId) {
      // An untitled timeline shows no project, unless it is the one its own
      // first edit is making (the place names it next).
      if (store.current && !making.current) {
        store.current = undefined;
        setProject(undefined);
        setDraft(createEditorDocument());
        setSession("untitled");
      }
      setState("ready");
      return;
    }
    if (store.current?.current.id === projectId) return;
    let cancelled = false;
    setState("loading");
    getProject(projectId)
      .then((found) => {
        if (cancelled) return;
        if (!found || found.archived) {
          store.current = undefined;
          setProject(undefined);
          setState("ready");
          go({ place: "project", mode, space: "timeline" });
          return;
        }
        adopt(found);
        setSession(found.id);
        setState("ready");
      })
      .catch((cause) => {
        if (cancelled) return;
        setNotice(messageFromError(cause));
        setState("failed");
      });
    return () => {
      cancelled = true;
    };
  }, [projectId, mode, go, adopt]);

  // An untitled timeline's project, made once by its first edit.
  const ensure = useCallback(async (): Promise<TimelineStore> => {
    if (store.current) return store.current;
    making.current ??= (async () => {
      const fresh = newProject(t("Untitled project"));
      const saved = await saveProject(
        { ...fresh, document: { ...fresh.document, timeline: draftRef.current } },
        null,
      );
      const made = adopt(saved);
      go({ place: "project", projectId: saved.id, mode, space: "timeline" });
      return made;
    })();
    try {
      return await making.current;
    } catch (cause) {
      making.current = undefined;
      throw cause;
    }
  }, [adopt, go, mode]);

  const report = useCallback((cause: unknown) => {
    if (mounted.current) setNotice(messageFromError(cause));
  }, []);

  /** Go elsewhere once every write asked here has landed, so the next place
   * reads the project as it is on screen. */
  const leave = useCallback(
    async (place: StudioPlace) => {
      try {
        await store.current?.flush();
      } catch (cause) {
        report(cause);
        return;
      }
      go(place);
    },
    [go, report],
  );

  const onChange = useCallback(
    (next: EditorDocument) => {
      if (exportingRef.current) return;
      // The native store refuses a document over its limit (a heavy LUT):
      // refused here, before it is shown as if it were kept.
      const document = store.current?.current.document;
      if (document && !projectDocumentFits({ ...document, timeline: next })) {
        setNotice(t("This film is too large to save. Reduce its script or LUTs."));
        return;
      }
      if (store.current) {
        void store.current.setTimeline(next).catch(report);
        return;
      }
      setDraft(next);
      void ensure()
        .then((made) => made.setTimeline(draftRef.current))
        .catch(report);
    },
    [ensure, report],
  );

  const reloadGallery = useCallback(() => {
    void listArtifacts()
      .then((items) => {
        if (mounted.current) setGallery(items);
      })
      .catch(() => undefined);
  }, []);
  useEffect(() => {
    reloadGallery();
    window.addEventListener(STUDIO_MEDIA_CHANGED_EVENT, reloadGallery);
    window.addEventListener(STUDIO_IMAGE_RECOVERED_EVENT, reloadGallery);
    return () => {
      window.removeEventListener(STUDIO_MEDIA_CHANGED_EVENT, reloadGallery);
      window.removeEventListener(STUDIO_IMAGE_RECOVERED_EVENT, reloadGallery);
    };
  }, [reloadGallery]);

  /** Files into the project, made first when it is untitled; the media then
   * shows them. */
  const file = useCallback(
    async (ids: string[]) => {
      const made = await ensure();
      await made.file(ids);
      window.dispatchEvent(new Event(STUDIO_MEDIA_CHANGED_EVENT));
    },
    [ensure],
  );

  // A chain from the video desk joins the cut once, each shot cut where its
  // successor took over, and its clips join the project.
  const applying = useRef<ChainShot[]>();
  useEffect(() => {
    if (!pendingCuts?.length || state !== "ready" || applying.current === pendingCuts) return;
    applying.current = pendingCuts;
    onPendingCutsApplied?.();
    const handle = timeline.current;
    void (async () => {
      const takes = await Promise.all(
        pendingCuts.map(async (cut, index) => ({
          title: cut.artifact.prompt?.slice(0, 60) || t("Shot {number}", { number: index + 1 }),
          artifactId: cut.artifact.id,
          seconds: await mediaSeconds(artifactSrc(cut.artifact), "video"),
          outSeconds: cut.outSeconds,
        })),
      );
      // Measured for this timeline: a project opened meanwhile is not it.
      if (timeline.current !== handle) return;
      const readable = takes.filter((take) => take.seconds > 0);
      if (readable.length < takes.length)
        setNotice(t("A clip of the chain could not be read. The others are in the timeline."));
      if (!readable.length) return;
      timeline.current?.apply(
        (doc) => appendTakes(doc, readable),
        pendingCuts.map((cut) => cut.artifact),
      );
      await file(readable.map((take) => take.artifactId));
    })().catch(report);
  }, [pendingCuts, state, onPendingCutsApplied, file, report]);

  const media = useMemo(
    () => (project ? montageArtifacts(project, gallery) : []),
    [project, gallery],
  );
  const value = project?.document.timeline ?? draft;
  const name = project?.name ?? t("Untitled project");

  const importFiles = useCallback(
    async (files: File[]) => {
      const imported: StudioArtifact[] = [];
      for (const item of files) {
        const kind = assetKindOf(item);
        if (!kind) {
          setNotice(t("{name} is not a picture, a clip or a sound.", { name: item.name }));
          continue;
        }
        imported.push(await importAssetFile(item, kind));
      }
      if (imported.length) await file(imported.map((artifact) => artifact.id));
      return imported;
    },
    [file],
  );

  return (
    <div className="studio-create studio-timeline-space">
      <ProjectSpaceHeader
        name={name}
        space="timeline"
        document={project?.document}
        made={Boolean(project)}
        unmadeHint={t("The project is made by its first edit.")}
        onSpace={(next) => {
          if (next === "create")
            void leave({ place: "project", projectId: project?.id ?? projectId, mode });
        }}
        onSection={(section) => {
          if (!project) return;
          void leave({
            place: "projects",
            section: "films",
            open: { projectId: project.id, section },
          });
        }}
      >
        <div ref={setActions} className="studio-timeline-actions" />
      </ProjectSpaceHeader>
      {notice ? (
        <p className="studio-create-notice-line" role="status">
          {notice}
        </p>
      ) : null}
      {state !== "ready" ? null : (
        <ProjectTimeline
          // A project opened afresh starts a fresh history.
          key={session}
          ref={timeline}
          value={value}
          onChange={onChange}
          artifacts={media}
          name={name}
          catalog={catalog}
          actionsSlot={actions}
          onImportFiles={importFiles}
          media={
            <StudioGalleryDesktop
              projectId={project?.id ?? null}
              onImported={async (artifact) => {
                try {
                  await file([artifact.id]);
                } catch (cause) {
                  report(cause);
                }
              }}
              onAddToTimeline={(artifact) => void timeline.current?.add([artifact])}
            />
          }
          addMenu={
            <TimelineAddMenu
              project={project}
              artifacts={gallery}
              catalog={catalog}
              timeline={timeline}
              disabled={exporting || state !== "ready"}
              onFile={file}
              onNotice={setNotice}
            />
          }
          exportDisabled={exporting || state !== "ready"}
          onExportStart={() => {
            if (exportingRef.current) return false;
            exportingRef.current = true;
            setExporting(true);
            return true;
          }}
          onExportEnd={() => {
            exportingRef.current = false;
            setExporting(false);
          }}
          onExportArtifact={async (artifact) => {
            // The export is the project's own film: it joins the project.
            await file([artifact.id]);
            reloadGallery();
          }}
        />
      )}
    </div>
  );
}
