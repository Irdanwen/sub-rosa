// The Studio's timeline (ADR-0061, laid out by ADR-0170): the project's media
// on the left, the black monitor and its transport in the middle, the
// inspector on the right, the tracks underneath with the tools above them.
// One renderer draws the monitor and records the export; one document holds
// the cut, and every change to it goes through `commit`, so it can be undone.

import { IconArrowRedoDown } from "central-icons/IconArrowRedoDown";
import { IconArrowUndoUp } from "central-icons/IconArrowUndoUp";
import { IconChevronDownSmall } from "central-icons/IconChevronDownSmall";
import { IconChevronLeft } from "central-icons/IconChevronLeft";
import { IconChevronRight } from "central-icons/IconChevronRight";
import { IconCursor1 } from "central-icons/IconCursor1";
import { IconFastForward } from "central-icons/IconFastForward";
import { IconMagnet } from "central-icons/IconMagnet";
import { IconPause } from "central-icons/IconPause";
import { IconPlay } from "central-icons/IconPlay";
import { IconRewind } from "central-icons/IconRewind";
import { IconScissors1 } from "central-icons/IconScissors1";
import { IconSparkle } from "central-icons/IconSparkle";
import { IconSplit } from "central-icons/IconSplit";
import { IconSquareBehindSquare1 } from "central-icons/IconSquareBehindSquare1";
import { IconText1 } from "central-icons/IconText1";
import { IconTrashCanSimple } from "central-icons/IconTrashCanSimple";
import { IconZoomIn } from "central-icons/IconZoomIn";
import { IconZoomOut } from "central-icons/IconZoomOut";
import {
  type DragEvent,
  forwardRef,
  type ReactNode,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { messageFromError } from "../../lib/errors";
import { t } from "../../lib/i18n";
import { artifactSrc, exportArtifact, saveArtifactFromBase64 } from "../../lib/studio/artifacts";
import { blobToBase64 } from "../../lib/studio/assemble";
import { formatElapsed } from "../../lib/studio/async-job";
import { EditorCompositor, recordEditor } from "../../lib/studio/editor/compositor";
import {
  createEditorClip,
  type EditorClip,
  type EditorDocument,
  type EditorTrack,
  duplicateClip,
  durationFrames,
  fps,
  isLocked,
  removeClip,
  replaceClip,
  resizeClip,
  resizeClipLeft,
  snapFrame,
  splitClip,
  titleTrack,
  validateEditorDocument,
} from "../../lib/studio/editor/document";
import { ducksUnderDialogue } from "../../lib/studio/editor/duck";
import {
  editorBundle,
  editorMediaPaths,
  interchangeProblems,
  montageSubtitles,
} from "../../lib/studio/editor/interchange";
import { MONTAGE_ARTIFACT_MIME, placeMedia } from "../../lib/studio/editor/montage";
import { montageJudge, reviewMontage } from "../../lib/studio/editor/review";
import type { JudgeVerdict } from "../../lib/studio/judge";
import { writeTimelineBundle } from "../../lib/studio/timeline/bundle";
import type { TimelineFormat } from "../../lib/studio/timeline/types";
import type { MediaCatalog, StudioArtifact } from "../../lib/studio/types";
import { Popover } from "../ui/Popover";
import { IdleCanvas } from "./stage/IdleCanvas";
import { TimelineInspector } from "./TimelineInspector";
import "./project-timeline.css";

type Tool = "select" | "cut";

/** What the space around the timeline may ask of it. Both are one change of
 * the cut, undone at once. */
export interface TimelineHandle {
  /** Place files, after the last clip of their track. */
  add: (artifacts: StudioArtifact[]) => Promise<void>;
  /** Apply a change made elsewhere (takes, music, a film). */
  apply: (change: (doc: EditorDocument) => EditorDocument, brought?: StudioArtifact[]) => void;
}

interface Props {
  value: EditorDocument;
  onChange: (value: EditorDocument) => void;
  artifacts: StudioArtifact[];
  /** The project's name: it names what is exported. */
  name: string;
  /** The project's media, drawn in the left column. */
  media?: ReactNode;
  /** More ways to add to the cut (takes, music, a film, the gallery). */
  addMenu?: ReactNode;
  /** Where Add, Review and Export go: the project's head, when it has a
   * place for them; otherwise the end of the tool row. */
  actionsSlot?: HTMLElement | null;
  /** Files from the Finder dropped on a track, brought into the project. */
  onImportFiles?: (files: File[]) => Promise<StudioArtifact[]>;
  /** The review needs a model that can see; without a catalog there is none. */
  catalog?: MediaCatalog;
  onExportArtifact: (artifact: StudioArtifact) => Promise<void>;
  exportDisabled: boolean;
  onExportStart: () => boolean;
  onExportEnd: () => void;
}

function timecode(frame: number, rate: number): string {
  const seconds = Math.floor(frame / rate),
    remainder = Math.floor(frame - seconds * rate);
  return `${Math.floor(seconds / 60)
    .toString()
    .padStart(
      2,
      "0",
    )}:${(seconds % 60).toString().padStart(2, "0")}:${remainder.toString().padStart(2, "0")}`;
}

/** How long a file lasts: a still five seconds, the rest measured. */
async function mediaDuration(artifact: StudioArtifact) {
  if (artifact.kind === "image") return 5;
  return new Promise<number>((resolve, reject) => {
    const media = document.createElement("video");
    media.preload = "metadata";
    const cleanup = () => {
      clearTimeout(timer);
      media.removeAttribute("src");
      media.load();
    };
    const timer = setTimeout(() => {
      cleanup();
      reject(new Error(t("Could not measure this media file.")));
    }, 15000);
    media.onloadedmetadata = () => {
      const duration = media.duration;
      cleanup();
      Number.isFinite(duration) && duration > 0
        ? resolve(duration)
        : reject(new Error(t("This media file has no readable duration.")));
    };
    media.onerror = () => {
      cleanup();
      reject(new Error(t("Could not open this media file.")));
    };
    media.src = artifactSrc(artifact);
  });
}

/** Seconds between two labels of the ruler, so labels stay apart. */
function rulerStep(zoom: number): number {
  return [1, 2, 5, 10, 15, 30, 60, 120, 300].find((step) => step * zoom >= 64) ?? 600;
}

/** The frame under a pointer, on a lane. */
function frameAt(event: { clientX: number }, lane: Element, rate: number, zoom: number) {
  const frame = Math.round(((event.clientX - lane.getBoundingClientRect().left) * rate) / zoom);
  return Number.isFinite(frame) ? Math.max(0, frame) : 0;
}

export const ProjectTimeline = forwardRef<TimelineHandle, Props>(function ProjectTimeline(
  {
    value,
    onChange,
    artifacts,
    name,
    media,
    addMenu,
    actionsSlot,
    onImportFiles,
    catalog,
    onExportArtifact,
    exportDisabled,
    onExportStart,
    onExportEnd,
  }: Props,
  ref,
) {
  const [selectedId, setSelectedId] = useState<string>();
  const [frame, setFrame] = useState(0),
    [playing, setPlaying] = useState(false),
    [zoom, setZoom] = useState(60),
    [snap, setSnap] = useState(true),
    [tool, setTool] = useState<Tool>("select");
  const [error, setError] = useState<string>(),
    [status, setStatus] = useState<string>();
  const [busy, setBusy] = useState(false),
    [ready, setReady] = useState(false),
    [progress, setProgress] = useState<number>();
  const [format, setFormat] = useState<TimelineFormat>("fcpxml"),
    [historyTick, setHistoryTick] = useState(0);
  const [drag, setDrag] = useState<{
    id: string;
    mode: "move" | "left" | "right";
    origin: number;
    delta: number;
  }>();
  const [dropTarget, setDropTarget] = useState<{ trackId: string; frame: number }>();
  const [keyframeMode, setKeyframeMode] = useState(false);
  const [verdict, setVerdict] = useState<JudgeVerdict>();
  const [reviewing, setReviewing] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  // Files brought in by a drop, known here before the parent's list catches
  // up, so the monitor never prepares a clip whose file it cannot find.
  const [brought, setBrought] = useState<StudioArtifact[]>([]);
  const known = useMemo(() => {
    const ids = new Set(artifacts.map((artifact) => artifact.id));
    return [...artifacts, ...brought.filter((artifact) => !ids.has(artifact.id))];
  }, [artifacts, brought]);
  const exportButton = useRef<HTMLButtonElement>(null);
  // A file measured for this editor lands in it, or nowhere: an editor
  // replaced by another project's while it measured adds nothing.
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  const canvas = useRef<HTMLCanvasElement>(null),
    renderer = useRef<EditorCompositor>(),
    abort = useRef<AbortController>();
  const history = useRef<{ past: EditorDocument[]; future: EditorDocument[] }>({
    past: [],
    future: [],
  });
  const lastValue = useRef(value);
  const expectedValue = useRef<EditorDocument>();
  if (value !== lastValue.current) {
    if (value !== expectedValue.current) history.current = { past: [], future: [] };
    lastValue.current = value;
    expectedValue.current = undefined;
  }
  const playhead = useRef(frame);
  playhead.current = frame;
  const selected = value.clips.find((clip) => clip.id === selectedId),
    locked = selected ? isLocked(value, selected) : false;
  const rate = fps(value),
    duration = durationFrames(value),
    end = Math.max(duration, rate * 10),
    local = selected ? Math.max(0, Math.min(selected.duration - 1, frame - selected.start)) : 0;
  const problems = validateEditorDocument(value),
    exchangeProblems = interchangeProblems(value, known);
  const commit = (next: EditorDocument) => {
    if (next === value) return;
    history.current.past.push(value);
    if (history.current.past.length > 80) history.current.past.shift();
    history.current.future = [];
    setHistoryTick((n) => n + 1);
    expectedValue.current = next;
    onChange(next);
  };
  const undo = () => {
    const previous = history.current.past.pop();
    if (previous) {
      history.current.future.push(value);
      expectedValue.current = previous;
      onChange(previous);
      setHistoryTick((n) => n + 1);
    }
  };
  const redo = () => {
    const next = history.current.future.pop();
    if (next) {
      history.current.past.push(value);
      expectedValue.current = next;
      onChange(next);
      setHistoryTick((n) => n + 1);
    }
  };
  const update = (clip: EditorClip) => commit(replaceClip(value, clip));
  const updateTrack = (track: EditorTrack) =>
    commit({
      ...value,
      tracks: value.tracks.map((existing) => (existing.id === track.id ? track : existing)),
    });

  useEffect(() => {
    if (!canvas.current) return;
    try {
      renderer.current = new EditorCompositor(canvas.current);
    } catch (cause) {
      setError(messageFromError(cause));
    }
    return () => {
      renderer.current?.dispose();
      renderer.current = undefined;
      abort.current?.abort();
    };
  }, []);
  useEffect(() => {
    const instance = renderer.current;
    if (!instance) return;
    let cancelled = false;
    setReady(false);
    setPlaying(false);
    void instance
      .prepare(value, known)
      .then(async () => {
        if (cancelled) return;
        await instance.seek(
          value,
          Math.min(playhead.current, Math.max(0, durationFrames(value) - 1)),
        );
        if (!cancelled) setReady(true);
      })
      .catch((cause) => {
        if (!cancelled) setError(messageFromError(cause));
      });
    return () => {
      cancelled = true;
    };
    // Seeking is separate from preparing source media.
  }, [value, known]);
  useEffect(() => {
    if (!ready || playing) return;
    let cancelled = false;
    void renderer.current?.seek(value, frame).catch((cause) => {
      if (!cancelled) setError(messageFromError(cause));
    });
    return () => {
      cancelled = true;
    };
  }, [frame, playing, ready, value]);
  useEffect(() => {
    const instance = renderer.current;
    if (!playing || !instance) return;
    let raf = 0,
      cancelled = false;
    const initial = playhead.current >= duration - 1 ? 0 : playhead.current;
    void instance
      .enableAudio(value)
      .then(async () => {
        if (cancelled) return;
        const start = await instance.startAudio(value, initial);
        if (cancelled) {
          instance.pause();
          return;
        }
        if (instance.audioWarnings.length) setStatus(instance.audioWarnings.join("\n"));
        const tick = () => {
          const at = initial + Math.max(0, ((performance.now() - start) * rate) / 1000);
          if (at >= duration) {
            setPlaying(false);
            setFrame(0);
            return;
          }
          instance.draw(value, at, true);
          setFrame(Math.floor(at));
          raf = requestAnimationFrame(tick);
        };
        tick();
      })
      .catch((cause) => {
        setError(messageFromError(cause));
        setPlaying(false);
      });
    return () => {
      cancelled = true;
      cancelAnimationFrame(raf);
      instance.pause();
    };
    // Playback owns the clock; updating the displayed frame must not restart it.
  }, [playing, value, duration, rate]);

  /** Place files, one after the other from where they were dropped, as one
   * change: undone at once. */
  async function addArtifacts(
    list: StudioArtifact[],
    at: { trackId?: string; frame?: number } = {},
  ) {
    if (!list.length) return;
    setError(undefined);
    setBusy(true);
    try {
      const seconds = await Promise.all(list.map(mediaDuration));
      if (!alive.current) return;
      // Measuring takes time: place on the cut as it is now, not as it was.
      const { value: base, commit: apply } = latest.current;
      let next = base;
      let last: EditorClip | undefined;
      let place = at;
      for (const [index, artifact] of list.entries()) {
        const placed = placeMedia(next, artifact, seconds[index], place);
        next = placed.doc;
        last = placed.clip;
        place = { trackId: placed.clip.trackId, frame: placed.clip.start + placed.clip.duration };
      }
      apply(next);
      if (last) {
        setSelectedId(last.id);
        setFrame(last.start);
      }
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setBusy(false);
    }
  }
  function addTitle() {
    let track = titleTrack(value);
    let tracks = value.tracks;
    if (!track) {
      track = {
        id: crypto.randomUUID(),
        name: t("Titles"),
        kind: "video",
        locked: false,
        muted: false,
        hidden: false,
      };
      tracks = [...tracks, track];
    }
    const clip = createEditorClip({
      trackId: track.id,
      name: t("Title"),
      title: t("Your title"),
      duration: Math.round(rate * 3),
      start: frame,
    });
    commit({ ...value, tracks, clips: [...value.clips, clip] });
    setSelectedId(clip.id);
  }
  const latest = useRef({ value, addArtifacts, commit });
  latest.current = { value, addArtifacts, commit };
  useImperativeHandle(
    ref,
    () => ({
      add: async (list) => {
        setBrought((current) => [...current, ...list]);
        await latest.current.addArtifacts(list);
      },
      apply: (change, list = []) => {
        if (list.length) setBrought((current) => [...current, ...list]);
        latest.current.commit(change(latest.current.value));
      },
    }),
    [],
  );
  async function review() {
    if (reviewing) return;
    const model = montageJudge(catalog);
    if (!model) {
      setError(t("No model on this account can look at pictures."));
      return;
    }
    setReviewing(true);
    setError(undefined);
    setVerdict(undefined);
    try {
      const result = await reviewMontage(value, known, model, name);
      setVerdict(result);
      if (!result) setStatus(t("The judge had nothing to say this time."));
    } finally {
      setReviewing(false);
    }
  }
  async function exportVideo(interchange = false) {
    setExportOpen(false);
    if (exportDisabled || !onExportStart()) return;
    setBusy(true);
    setError(undefined);
    setStatus(undefined);
    setPlaying(false);
    abort.current = new AbortController();
    try {
      const snapshot = structuredClone(value),
        result = await recordEditor(snapshot, known, {
          signal: abort.current.signal,
          onProgress: setProgress,
        });
      const artifact = await saveArtifactFromBase64(
        await blobToBase64(result.blob),
        result.extension,
        { kind: "video", model: "assembly", prompt: name },
      );
      await onExportArtifact(artifact);
      if (interchange) {
        const output = await writeTimelineBundle(
          {
            name,
            width: snapshot.width,
            height: snapshot.height,
            frameRate: snapshot.frameRate,
            clips: [
              {
                artifact,
                name: t("Rendered montage"),
                inSeconds: 0,
                outSeconds: durationFrames(snapshot) / fps(snapshot),
                sourceDurationSeconds: durationFrames(snapshot) / fps(snapshot),
                hasAudio: true,
              },
            ],
            editorDocument: JSON.stringify(snapshot),
            additionalMedia: editorMediaPaths(snapshot, known),
            // A rendered film keeps the lines' subtitles beside it.
            ...montageSubtitles(snapshot, known),
          },
          format,
        );
        setStatus(
          [
            ...result.warnings,
            output.cancelled
              ? t("Export cancelled. Your montage is saved.")
              : t("Your montage bundle is ready."),
          ].join("\n"),
        );
      } else {
        await exportArtifact(artifact);
        setStatus([...result.warnings, t("Your video is saved in the gallery.")].join("\n"));
      }
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setBusy(false);
      setProgress(undefined);
      abort.current = undefined;
      onExportEnd();
    }
  }
  async function exportInterchange() {
    if (exchangeProblems.length) {
      await exportVideo(true);
      return;
    }
    setExportOpen(false);
    if (exportDisabled || !onExportStart()) return;
    setBusy(true);
    setError(undefined);
    try {
      const result = await writeTimelineBundle(
        { ...editorBundle(value, known, name), editorDocument: JSON.stringify(value) },
        format,
      );
      setStatus(
        result.cancelled
          ? t("Export cancelled. Your montage is saved.")
          : t("Your montage bundle is ready."),
      );
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setBusy(false);
      onExportEnd();
    }
  }
  function finishDrag() {
    if (!drag) return;
    const clip = value.clips.find((clip) => clip.id === drag.id);
    setDrag(undefined);
    if (!clip) return;
    if (drag.mode === "move") {
      const start = Math.max(0, clip.start + drag.delta);
      update({
        ...clip,
        start: snap ? snapFrame(value, start, clip.id, (rate * 6) / zoom) : start,
      });
    } else if (drag.mode === "left") commit(resizeClipLeft(value, clip.id, drag.delta));
    else commit(resizeClip(value, clip.id, clip.duration + drag.delta));
  }
  function laneDragOver(event: DragEvent<HTMLDivElement>, track: EditorTrack) {
    const types = event.dataTransfer.types;
    if (!types.includes(MONTAGE_ARTIFACT_MIME) && !types.includes("Files")) return;
    event.preventDefault();
    if (track.locked || busy) {
      event.dataTransfer.dropEffect = "none";
      return;
    }
    event.dataTransfer.dropEffect = "copy";
    setDropTarget({ trackId: track.id, frame: frameAt(event, event.currentTarget, rate, zoom) });
  }
  async function laneDrop(event: DragEvent<HTMLDivElement>, track: EditorTrack) {
    event.preventDefault();
    setDropTarget(undefined);
    if (track.locked || busy) return;
    const at = { trackId: track.id, frame: frameAt(event, event.currentTarget, rate, zoom) };
    const id = event.dataTransfer.getData(MONTAGE_ARTIFACT_MIME);
    if (id) {
      const artifact = known.find((item) => item.id === id);
      if (artifact) await addArtifacts([artifact], at);
      else setError(t("That file is not in this project yet."));
      return;
    }
    const files = [...event.dataTransfer.files];
    if (!files.length || !onImportFiles) return;
    setBusy(true);
    try {
      const imported = await onImportFiles(files);
      setBrought((current) => [...current, ...imported]);
      setBusy(false);
      await addArtifacts(imported, at);
    } catch (cause) {
      setError(messageFromError(cause));
    } finally {
      setBusy(false);
    }
  }
  const splittable = (clip: EditorClip | undefined, at: number) =>
    clip && !isLocked(value, clip) && at > clip.start && at < clip.start + clip.duration;
  const step = rulerStep(zoom);
  const seconds = end / rate;
  const exportSeconds = duration / rate;
  const finish = (
    <div className="project-timeline-group project-timeline-finish">
      {addMenu}
      <button
        type="button"
        disabled={!duration || busy || reviewing}
        onClick={() => void review()}
        title={t("A model looks at one frame per shot and says what is weak")}
      >
        <IconSparkle size={16} aria-hidden="true" />
        {reviewing ? t("Watching it...") : t("Review the cut")}
      </button>
      <button
        ref={exportButton}
        type="button"
        className="project-timeline-primary"
        aria-haspopup="dialog"
        aria-expanded={exportOpen}
        disabled={!duration || busy || exportDisabled || problems.length > 0}
        onClick={() => setExportOpen(!exportOpen)}
      >
        {t("Export")}
        <IconChevronDownSmall size={14} aria-hidden="true" />
      </button>
      <Popover
        anchorRef={exportButton}
        open={exportOpen}
        onClose={() => setExportOpen(false)}
        label={t("Export")}
        className="project-timeline-export"
        tone="stage"
        width={320}
      >
        <section>
          <h4>{t("The film")}</h4>
          <p className="project-timeline-help">
            {t(
              "A video file, saved in the gallery and the project. It records in real time: about {duration}. Keep the app open until it finishes.",
              { duration: formatElapsed(exportSeconds * 1000) },
            )}{" "}
            {t("Its sound is set to one steady level.")}
          </p>
          <button
            type="button"
            className="project-timeline-primary"
            onClick={() => void exportVideo()}
          >
            {t("Export the film")}
          </button>
        </section>
        <section>
          <h4>{t("An editable montage")}</h4>
          <p className="project-timeline-help">
            {t(
              "The bundle contains copies of your media and the original Sub Rosa montage document.",
            )}
          </p>
          <label className="project-timeline-field">
            <span>{t("For")}</span>
            <select
              value={format}
              onChange={(event) => setFormat(event.target.value as TimelineFormat)}
            >
              <option value="fcpxml">{t("Final Cut Pro and Resolve")}</option>
              <option value="xmeml">{t("Premiere Pro")}</option>
            </select>
          </label>
          {!!exchangeProblems.length && (
            <p className="project-timeline-help">
              {t(
                "These edits need to be rendered into the exported video: {effects}. The original Sub Rosa montage keeps them editable.",
                { effects: exchangeProblems.join(", ") },
              )}
            </p>
          )}
          <button type="button" onClick={() => void exportInterchange()}>
            {exchangeProblems.length ? t("Render and export bundle") : t("Export montage bundle")}
          </button>
        </section>
      </Popover>
    </div>
  );
  return (
    <section
      className="project-timeline"
      aria-label={t("Montage editor")}
      data-history={historyTick}
      data-tool={tool}
    >
      {media ? <div className="project-timeline-media">{media}</div> : null}
      <div className="project-timeline-monitor project-timeline-pane">
        <div className="project-timeline-screen">
          <canvas ref={canvas} aria-label={t("Montage preview")} />
          {value.clips.length === 0 ? (
            // The monitor before anything is cut: the darkroom's light and
            // the rose, saying what goes here, gone at the first clip.
            <IdleCanvas
              seed="timeline"
              hint={t("Drag a clip from the media onto a track, or add it with its +.")}
            />
          ) : null}
        </div>
        <div className="project-timeline-transport">
          <span className="project-timeline-time">
            {timecode(frame, rate)} / {timecode(duration, rate)}
          </span>
          <div className="project-timeline-transport-keys">
            <button
              type="button"
              className="project-timeline-icon"
              disabled={busy}
              onClick={() => {
                setPlaying(false);
                setFrame(0);
              }}
              aria-label={t("Go to start")}
            >
              <IconRewind size={16} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="project-timeline-icon"
              disabled={busy}
              onClick={() => {
                setPlaying(false);
                setFrame(Math.max(0, frame - 1));
              }}
              aria-label={t("Previous frame")}
            >
              <IconChevronLeft size={16} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="project-timeline-icon project-timeline-play"
              disabled={!ready || !duration || busy || problems.length > 0}
              onClick={() => setPlaying(!playing)}
              aria-label={playing ? t("Pause") : t("Play")}
            >
              {playing ? (
                <IconPause size={18} aria-hidden="true" />
              ) : (
                <IconPlay size={18} aria-hidden="true" />
              )}
            </button>
            <button
              type="button"
              className="project-timeline-icon"
              disabled={busy}
              onClick={() => {
                setPlaying(false);
                setFrame(Math.min(Math.max(0, duration - 1), frame + 1));
              }}
              aria-label={t("Next frame")}
            >
              <IconChevronRight size={16} aria-hidden="true" />
            </button>
            <button
              type="button"
              className="project-timeline-icon"
              disabled={busy}
              onClick={() => {
                setPlaying(false);
                setFrame(Math.max(0, duration - 1));
              }}
              aria-label={t("Go to end")}
            >
              <IconFastForward size={16} aria-hidden="true" />
            </button>
          </div>
          <span className="project-timeline-time">
            {t("{width} × {height}, {rate} fps", {
              width: value.width,
              height: value.height,
              rate: Number(rate.toFixed(3)),
            })}
          </span>
        </div>
        <div className="project-timeline-notices">
          {error && (
            <p className="project-timeline-error" role="alert">
              {error}
            </p>
          )}
          {status && <p role="status">{status}</p>}
          {progress !== undefined && (
            <div className="project-timeline-progress">
              <progress value={progress} max={1} />
              <span>{t("Exporting: {percent}%", { percent: Math.round(progress * 100) })}</span>
              <button type="button" onClick={() => abort.current?.abort()}>
                {t("Cancel export")}
              </button>
            </div>
          )}
          {verdict ? (
            <div className="project-timeline-verdict" data-passes={verdict.passes}>
              <p>
                {verdict.score}/10 {verdict.summary}
              </p>
              {verdict.weakest.length > 0 ? (
                <ul>
                  {verdict.weakest.map((weakness) => (
                    <li key={`${weakness.label}-${weakness.why}`}>
                      <strong>{weakness.label}</strong> {weakness.why}
                    </li>
                  ))}
                </ul>
              ) : null}
            </div>
          ) : null}
          {!!problems.length && (
            <ul className="project-timeline-error">
              {problems.map((problem) => (
                <li key={problem}>{problem}</li>
              ))}
            </ul>
          )}
        </div>
      </div>
      <TimelineInspector
        value={value}
        selected={selected}
        locked={locked}
        busy={busy}
        local={local}
        keyframeMode={keyframeMode}
        onKeyframeMode={setKeyframeMode}
        commit={commit}
        update={update}
        onSeek={setFrame}
        onError={setError}
      />
      <div
        className="project-timeline-tools project-timeline-pane"
        role="toolbar"
        aria-label={t("Timeline tools")}
      >
        <div className="project-timeline-group">
          <button
            type="button"
            aria-pressed={tool === "select"}
            onClick={() => setTool("select")}
            title={t("Select and move clips")}
          >
            <IconCursor1 size={16} aria-hidden="true" />
            {t("Selection")}
          </button>
          <button
            type="button"
            aria-pressed={tool === "cut"}
            onClick={() => setTool("cut")}
            title={t("Click a clip to cut it there")}
          >
            <IconScissors1 size={16} aria-hidden="true" />
            {t("Cut clips")}
          </button>
          <button
            type="button"
            disabled={busy || !splittable(selected, frame)}
            onClick={() => selected && commit(splitClip(value, selected.id, frame))}
            title={t("Split the selected clip at the playhead")}
          >
            <IconSplit size={16} aria-hidden="true" />
            {t("Split")}
          </button>
          <button type="button" onClick={addTitle} disabled={busy} title={t("Add a title")}>
            <IconText1 size={16} aria-hidden="true" />
            {t("Text")}
          </button>
        </div>
        <div className="project-timeline-group">
          <button
            type="button"
            className="project-timeline-icon"
            onClick={undo}
            disabled={!history.current.past.length || busy}
            aria-label={t("Undo")}
            title={t("Undo")}
          >
            <IconArrowUndoUp size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            className="project-timeline-icon"
            onClick={redo}
            disabled={!history.current.future.length || busy}
            aria-label={t("Redo")}
            title={t("Redo")}
          >
            <IconArrowRedoDown size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            className="project-timeline-icon"
            disabled={!selected || locked || busy}
            onClick={() => selected && commit(duplicateClip(value, selected.id))}
            aria-label={t("Duplicate")}
            title={t("Duplicate")}
          >
            <IconSquareBehindSquare1 size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            className="project-timeline-icon"
            disabled={!selected || locked || busy}
            onClick={() => selected && commit(removeClip(value, selected.id))}
            aria-label={t("Delete")}
            title={t("Delete")}
          >
            <IconTrashCanSimple size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            disabled={!selected || locked || busy}
            onClick={() => selected && commit(removeClip(value, selected.id, true))}
          >
            {t("Delete and close gap")}
          </button>
        </div>
        <div className="project-timeline-group">
          <button
            type="button"
            className="project-timeline-icon"
            aria-pressed={snap}
            onClick={() => setSnap(!snap)}
            aria-label={t("Snap")}
            title={t("Snap")}
          >
            <IconMagnet size={16} aria-hidden="true" />
          </button>
          <button
            type="button"
            className="project-timeline-icon"
            disabled={zoom <= 10}
            onClick={() => setZoom(Math.max(10, Math.round(zoom / 1.5)))}
            aria-label={t("Zoom out")}
            title={t("Zoom out")}
          >
            <IconZoomOut size={16} aria-hidden="true" />
          </button>
          <input
            type="range"
            min={10}
            max={240}
            value={zoom}
            aria-label={t("Zoom")}
            onChange={(event) => setZoom(Number(event.target.value))}
          />
          <button
            type="button"
            className="project-timeline-icon"
            disabled={zoom >= 240}
            onClick={() => setZoom(Math.min(240, Math.round(zoom * 1.5)))}
            aria-label={t("Zoom in")}
            title={t("Zoom in")}
          >
            <IconZoomIn size={16} aria-hidden="true" />
          </button>
        </div>
        {actionsSlot ? null : finish}
      </div>
      <div className="project-timeline-scroll project-timeline-pane">
        <div
          className="project-timeline-track-sheet"
          style={{ minWidth: Math.max(700, seconds * zoom + 160) }}
        >
          <div className="project-timeline-ruler">
            <span>{t("Tracks")}</span>
            <div className="project-timeline-ruler-scale">
              <div className="project-timeline-ticks" aria-hidden="true">
                {Array.from({ length: Math.floor(seconds / step) + 1 }, (_, i) => i * step).map(
                  (second) => (
                    <span key={second} style={{ left: second * zoom }}>
                      {timecode(second * rate, rate).slice(0, 5)}
                    </span>
                  ),
                )}
              </div>
              <input
                type="range"
                min={0}
                max={Math.max(1, end - 1)}
                value={Math.min(frame, Math.max(1, end - 1))}
                style={{ width: seconds * zoom }}
                aria-label={t("Playhead")}
                onChange={(event) => {
                  setPlaying(false);
                  setFrame(Number(event.target.value));
                }}
              />
            </div>
          </div>
          {value.tracks.map((track) => (
            <div className="project-timeline-track-row" key={track.id}>
              <div className="project-timeline-track-label">
                <input
                  aria-label={t("Track name")}
                  value={track.name}
                  disabled={busy}
                  onChange={(event) => updateTrack({ ...track, name: event.target.value })}
                />
                <div>
                  <button
                    type="button"
                    aria-pressed={track.locked}
                    disabled={busy}
                    onClick={() => updateTrack({ ...track, locked: !track.locked })}
                  >
                    {track.locked ? t("Unlock") : t("Lock")}
                  </button>
                  <button
                    type="button"
                    aria-pressed={track.muted}
                    disabled={busy}
                    onClick={() => updateTrack({ ...track, muted: !track.muted })}
                  >
                    {track.muted ? t("Unmute") : t("Mute")}
                  </button>
                  {track.kind === "audio" && track.id !== "dialogue" && (
                    <button
                      type="button"
                      aria-pressed={ducksUnderDialogue(track)}
                      disabled={busy}
                      title={t("Lower this track while someone speaks on the dialogue track")}
                      onClick={() =>
                        updateTrack({ ...track, duckUnderDialogue: !ducksUnderDialogue(track) })
                      }
                    >
                      {t("Duck under dialogue")}
                    </button>
                  )}
                  {track.kind === "video" && (
                    <button
                      type="button"
                      aria-pressed={track.hidden}
                      disabled={busy}
                      onClick={() => updateTrack({ ...track, hidden: !track.hidden })}
                    >
                      {track.hidden ? t("Show") : t("Hide")}
                    </button>
                  )}
                </div>
              </div>
              {/* biome-ignore lint/a11y/noStaticElementInteractions: a drop zone; the media's "Add to the timeline" is the keyboard way in */}
              <div
                className="project-timeline-lane"
                data-kind={track.kind}
                data-drop={dropTarget?.trackId === track.id ? "true" : undefined}
                style={{ backgroundSize: `${zoom}px 100%` }}
                onDragOver={(event) => laneDragOver(event, track)}
                onDragLeave={(event) => {
                  if (event.currentTarget.contains(event.relatedTarget as Node | null)) return;
                  setDropTarget(undefined);
                }}
                onDrop={(event) => void laneDrop(event, track)}
              >
                <div
                  className="project-timeline-playhead"
                  style={{ left: (frame / rate) * zoom }}
                />
                {dropTarget?.trackId === track.id ? (
                  <div
                    className="project-timeline-drop-mark"
                    style={{ left: (dropTarget.frame / rate) * zoom }}
                  />
                ) : null}
                {value.clips
                  .filter((clip) => clip.trackId === track.id)
                  .map((clip) => {
                    const moving = drag?.id === clip.id ? drag : undefined;
                    const start =
                      clip.start +
                      (moving?.mode === "move"
                        ? moving.delta
                        : moving?.mode === "left"
                          ? Math.max(0, moving.delta)
                          : 0);
                    const length =
                      clip.duration +
                      (moving?.mode === "left"
                        ? -Math.max(0, moving.delta)
                        : moving?.mode === "right"
                          ? Math.min(0, moving.delta)
                          : 0);
                    const trims = tool === "select" && !track.locked && !busy;
                    return (
                      <div
                        className={`project-timeline-clip${clip.id === selectedId ? " is-selected" : ""}${track.kind === "audio" ? " is-audio" : ""}${clip.title !== undefined ? " is-title" : ""}`}
                        key={clip.id}
                        style={{
                          left: (Math.max(0, start) / rate) * zoom,
                          width: (Math.max(1, length) / rate) * zoom,
                        }}
                      >
                        <button
                          type="button"
                          className="project-timeline-trim-handle"
                          aria-label={t("Trim clip start")}
                          disabled={!trims}
                          onPointerDown={(event) => {
                            event.currentTarget.setPointerCapture(event.pointerId);
                            setSelectedId(clip.id);
                            setDrag({ id: clip.id, mode: "left", origin: event.clientX, delta: 0 });
                          }}
                          onPointerMove={(event) => {
                            if (drag?.id === clip.id && drag.mode === "left")
                              setDrag({
                                ...drag,
                                delta: Math.min(
                                  clip.duration - 1,
                                  Math.round(((event.clientX - drag.origin) * rate) / zoom),
                                ),
                              });
                          }}
                          onPointerUp={finishDrag}
                          onPointerCancel={() => setDrag(undefined)}
                        />
                        <button
                          type="button"
                          className="project-timeline-clip-body"
                          aria-pressed={clip.id === selectedId}
                          aria-label={
                            tool === "cut" ? t("Cut {name} here", { name: clip.name }) : undefined
                          }
                          onClick={(event) => {
                            setSelectedId(clip.id);
                            if (tool === "cut") {
                              // A pointer cuts where it clicked; the keyboard,
                              // which has no position, at the playhead.
                              const lane = event.currentTarget.closest(".project-timeline-lane");
                              const at =
                                event.detail === 0 || !lane
                                  ? frame
                                  : frameAt(event, lane, rate, zoom);
                              if (splittable(clip, at)) commit(splitClip(value, clip.id, at));
                              return;
                            }
                            if (!playing) setFrame(clip.start);
                          }}
                          onPointerDown={(event) => {
                            setSelectedId(clip.id);
                            if (tool !== "select" || track.locked || busy) return;
                            event.currentTarget.setPointerCapture(event.pointerId);
                            setDrag({ id: clip.id, mode: "move", origin: event.clientX, delta: 0 });
                          }}
                          onPointerMove={(event) => {
                            if (drag?.id === clip.id && drag.mode === "move")
                              setDrag({
                                ...drag,
                                delta: Math.round(((event.clientX - drag.origin) * rate) / zoom),
                              });
                          }}
                          onPointerUp={finishDrag}
                          onPointerCancel={() => setDrag(undefined)}
                        >
                          <span>{clip.name}</span>
                          <small>{timecode(clip.duration, rate)}</small>
                        </button>
                        <button
                          type="button"
                          className="project-timeline-trim-handle"
                          aria-label={t("Trim clip end")}
                          disabled={!trims}
                          onPointerDown={(event) => {
                            event.currentTarget.setPointerCapture(event.pointerId);
                            setSelectedId(clip.id);
                            setDrag({
                              id: clip.id,
                              mode: "right",
                              origin: event.clientX,
                              delta: 0,
                            });
                          }}
                          onPointerMove={(event) => {
                            if (drag?.id === clip.id && drag.mode === "right")
                              setDrag({
                                ...drag,
                                delta: Math.max(
                                  1 - clip.duration,
                                  Math.round(((event.clientX - drag.origin) * rate) / zoom),
                                ),
                              });
                          }}
                          onPointerUp={finishDrag}
                          onPointerCancel={() => setDrag(undefined)}
                        />
                      </div>
                    );
                  })}
              </div>
            </div>
          ))}
          <div className="project-timeline-footer">
            {(["video", "audio"] as const).map((kind) => (
              <button
                key={kind}
                type="button"
                disabled={busy}
                onClick={() =>
                  commit({
                    ...value,
                    tracks: [
                      ...value.tracks,
                      {
                        id: crypto.randomUUID(),
                        name: kind === "video" ? t("Picture track") : t("Audio track"),
                        kind,
                        locked: false,
                        muted: false,
                        hidden: false,
                      },
                    ],
                  })
                }
              >
                {kind === "video" ? t("Add picture track") : t("Add audio track")}
              </button>
            ))}
            <span className="project-timeline-help">
              {t(
                "Drag media onto a track. Drag clips to move them, their edges to trim. Positions and cuts use whole frames.",
              )}
            </span>
          </div>
        </div>
      </div>
      {actionsSlot ? createPortal(finish, actionsSlot) : null}
    </section>
  );
});
