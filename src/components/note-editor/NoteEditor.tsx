import { intlLocale, t } from "../../lib/i18n";
import { turnIdForTime } from "../../lib/chapters";
import { IconClapboard } from "central-icons/IconClapboard";
import { requestFilmFromNote } from "../../lib/film-from-note";
import { listFilms } from "../../lib/tauri";
import type { NoteExportFormat, NoteExportResult, PaperSize } from "../../lib/note-export";
import { NoteExportMenu } from "./NoteExportMenu";
import { PageViewToggle, WordProcessorToggle } from "./WordProcessorToggle";
import { NoteSummaryPanel } from "./NoteSummaryPanel";
import { MeetingTaskPanel } from "../code/meeting/MeetingTaskPanel";
import { isMobilePlatform } from "../../lib/mobile";
import { IconClipboard } from "central-icons/IconClipboard";
import { IconChevronRightSmall } from "central-icons/IconChevronRightSmall";
import { IconBookSimple } from "central-icons/IconBookSimple";
import { IconChainLink1 } from "central-icons/IconChainLink1";
import { IconSparkle3 } from "central-icons/IconSparkle3";
import { IconProjects } from "central-icons/IconProjects";
import { IconMagnifyingGlass } from "central-icons/IconMagnifyingGlass";
import { IconMicrophoneOff } from "central-icons/IconMicrophoneOff";
import { IconPlusMedium } from "central-icons/IconPlusMedium";
import { IconMicrophone as IconMicrophoneLine } from "central-icons/IconMicrophone";
import { IconVolumeFull } from "central-icons/IconVolumeFull";
import { IconCheckmark1 } from "central-icons-filled/IconCheckmark1";
import { IconChevronBottom } from "central-icons-filled/IconChevronBottom";
import { IconMicrophone } from "central-icons-filled/IconMicrophone";
import { AnimatePresence, motion } from "framer-motion";
import { EASE_OUT } from "../../lib/motion";
import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import type {
  FolderDto,
  LiveTranscriptEventDto,
  NoteDto,
  RecordingSourceMode,
  RecordingSourceReadinessDto,
  RecordingStatusDto,
  RecoverableRecordingDto,
  TranscriptDto,
} from "../../lib/tauri";
import { DotSpinner } from "../DotSpinner";
import { ProcessingProgressIndicator, processingStageStatus } from "./ProcessingProgressIndicator";
import { ProcessingResumeNotice } from "./ProcessingResumeNotice";
import { InlineNotice } from "../ui/InlineNotice";
import { SegmentedControl } from "../ui/SegmentedControl";
import { RecorderBar } from "../recorder/RecorderBar";
import { SourceModeChoice } from "../recorder/SourceModeChoice";
import { sourceModeIncludesMicrophone } from "../../lib/recording-source-mode";
import { recordingWarningMessage } from "../../lib/recording-warnings";
import { NoteRecoveryPrompt } from "../recorder/NoteRecoveryPrompt";
import { isMacLikePlatform } from "../../lib/platform";
import { usePlatformCapabilities } from "../../lib/platform-capabilities";
import { systemAudioAvailability } from "../../lib/source-readiness";
import {
  isInvalidJuneResponseMessage,
  NoteFailureBanner,
  userFacingFailureMessage,
} from "./NoteFailureBanner";
import { NotePreview } from "./NotePreview";
import { MeetingBadge } from "../calendar/MeetingContext";
import { ListenButton } from "./ListenButton";

type NoteEditorProps = {
  note: NoteDto;
  folders: FolderDto[];
  recordingStatus?: RecordingStatusDto;
  recordingDisabled?: boolean;
  liveTranscript?: LiveTranscriptEventDto[];
  sourceMode: RecordingSourceMode;
  sourceReadiness?: RecordingSourceReadinessDto;
  recovery?: RecoverableRecordingDto;
  onTitleChange: (title: string) => void;
  /** Write the note as a file (desktop; the phone's note menu has its own). */
  onExport?: (format: NoteExportFormat, paper: PaperSize) => Promise<NoteExportResult>;
  /** Make a link a reader opens in a browser. Absent when there is no account
   * to hold the ciphertext: a share needs somewhere to put it. */
  onShare?: () => void;
  /** "Ask this note": a question answered from this note alone, cited. */
  onAskNote?: () => void;
  onContentChange: (noteId: string, content: string) => void;
  onSourceModeChange: (mode: RecordingSourceMode) => void;
  onEnableSystemAudio: () => void;
  onEnableMicrophone: () => void;
  microphoneBlocked: boolean;
  /** This note's take records the microphone alone although the computer
   * was asked for; the recorder says so while it runs. */
  computerFallback?: boolean;
  onStartRecording: () => void;
  onPauseRecording: (sessionId: string) => void;
  onResumeRecording: (sessionId: string) => void;
  onFinishRecording: (sessionId: string) => void;
  onRetry: () => void | Promise<void>;
  onTopUp?: () => void;
  topUpLabel?: string;
  onRecoverRecording: (sessionId: string) => void;
  onDiscardRecording: (sessionId: string) => void;
  onAssignFolder: (folderId: string) => void;
  onRemoveFolder: (folderId: string) => void;
  onCreateAndAssignFolder: (name: string) => void;
  onNavigateToFolder?: (folderId: string) => void;
  /** Replaces the folder popover with the shell's own picker (the phone's
   * sheet: a 280px popover anchored after the date ran off a phone screen). */
  onOpenFolderPicker?: () => void;
  /** Folders the chip does not name: the phone's Archive is a folder, and a
   * note filed in a project and then archived is still in that project. */
  unlistedFolderIds?: string[];
  onTabChange: (tab: NoteTab) => void;
};

export type NoteTab = "notes" | "transcription" | "summary";

const BASE_TABS = [
  { value: "notes", label: t("Notes") },
  { value: "transcription", label: t("Transcription") },
] as const;

/** The long-form reading (ADR-0027). Offered only once there is a transcript
 * to read: a tab that can never do anything is noise on every short note. */
const SUMMARY_TAB = { value: "summary", label: t("Summary") } as const;

function sourceLabel(source?: string) {
  return source === "system" ? t("Computer") : t("Microphone");
}

/** Normalise a turn's source to one of the two filterable buckets — an
 * absent source is treated as microphone, matching sourceLabel. */
function sourceKey(source?: string): "microphone" | "system" {
  return source === "system" ? "system" : "microphone";
}

type SourceFilter = "all" | "microphone" | "system";

type RenderedTranscriptTurn = TranscriptDto & {
  preview?: boolean;
  stability?: LiveTranscriptEventDto["stability"];
};

const SOURCE_FILTERS = [
  { value: "all", label: t("All") },
  { value: "microphone", label: t("Microphone") },
  { value: "system", label: t("Computer") },
] as const;

const RECORD_CONSENT_REVEAL_DELAY_MS = 420;
const RECORD_CONSENT_AUTO_HIDE_MS = 5000;

function formatTurnTime(startMs?: number, endMs?: number) {
  if (startMs === undefined || endMs === undefined || endMs <= startMs) {
    return null;
  }
  const format = (value: number) => {
    const seconds = Math.max(0, Math.round(value / 1000));
    const minutes = Math.floor(seconds / 60);
    return `${minutes}:${String(seconds % 60).padStart(2, "0")}`;
  };
  return `${format(startMs)}-${format(endMs)}`;
}

/** Same prefix as every other stored preference in this app. */
const READING_MODE_KEY = "os-june:note-reading";

export function NoteEditor({
  note,
  folders,
  recordingStatus,
  recordingDisabled = false,
  liveTranscript = [],
  sourceMode,
  sourceReadiness,
  recovery,
  onTitleChange,
  onExport,
  onShare,
  onAskNote,
  onContentChange,
  onSourceModeChange,
  onEnableSystemAudio,
  onEnableMicrophone,
  microphoneBlocked,
  computerFallback = false,
  onStartRecording,
  onPauseRecording,
  onResumeRecording,
  onFinishRecording,
  onRetry,
  onTopUp,
  topUpLabel,
  onRecoverRecording,
  onDiscardRecording,
  onAssignFolder,
  onRemoveFolder,
  onCreateAndAssignFolder,
  onNavigateToFolder,
  onOpenFolderPicker,
  unlistedFolderIds,
  onTabChange,
}: NoteEditorProps) {
  const content = note.editedContent ?? note.generatedContent ?? "";
  // Whether this note has been read as shots, and how many. Undefined means
  // it has not - the affordance is absent rather than disabled, because
  // "this is not a film" is not an error the user can act on.
  const [filmShotCount, setFilmShotCount] = useState<number | undefined>(undefined);
  useEffect(() => {
    let cancelled = false;
    listFilms()
      .then((films) => {
        if (cancelled) return;
        const found = Array.isArray(films)
          ? films.find((film) => film.noteId === note.id)
          : undefined;
        setFilmShotCount(found ? found.shotCount : undefined);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [note.id]);
  const hasTranscript = Boolean(note.transcript?.text?.trim());
  const tabs = useMemo(
    () => (hasTranscript ? [...BASE_TABS, SUMMARY_TAB] : [...BASE_TABS]),
    [hasTranscript],
  );
  const storedTab = (note.activeTab ?? "notes") as NoteTab;
  // A note whose transcript was deleted must not be stuck on a tab that is no
  // longer offered.
  const activeTab: NoteTab = tabs.some((tab) => tab.value === storedTab) ? storedTab : "notes";
  const activeTabRef = useRef<NoteTab>(activeTab);
  activeTabRef.current = activeTab;
  const sourceTranscripts = orderedVisibleSourceTranscripts(note);
  const liveTranscriptTurns = useMemo(
    () => liveTranscript.map(liveTranscriptEventToTurn),
    [liveTranscript],
  );
  const transcriptTurns = useMemo(
    () =>
      [...sourceTranscripts, ...liveTranscriptTurns]
        .map((turn, index) => ({ turn, index }))
        .sort(compareSourceTranscriptOrder)
        .map(({ turn }) => turn),
    [sourceTranscripts, liveTranscriptTurns],
  );
  // A chapter is a way into the transcript (ADR-0026 keeps this module out of
  // the media-player business). Switching tabs unmounts the summary, so the
  // turn to scroll to is remembered and honoured once the transcript renders.
  const [pendingJumpTurnId, setPendingJumpTurnId] = useState<string | null>(null);
  const jumpToTime = useCallback(
    (startMs: number) => {
      const turnId = turnIdForTime(transcriptTurns, startMs);
      if (!turnId) return;
      setPendingJumpTurnId(turnId);
      onTabChange("transcription");
    },
    [onTabChange, transcriptTurns],
  );

  useEffect(() => {
    if (!pendingJumpTurnId || activeTabRef.current !== "transcription") return;
    const element = document.querySelector<HTMLElement>(
      `[data-turn-id="${CSS.escape(pendingJumpTurnId)}"]`,
    );
    setPendingJumpTurnId(null);
    if (!element) return;
    element.scrollIntoView({ behavior: "smooth", block: "center" });
    // A brief highlight, so the eye lands on the right turn rather than on
    // whatever happens to be in the middle of the viewport.
    element.setAttribute("data-jumped", "true");
    const timer = window.setTimeout(() => element.removeAttribute("data-jumped"), 1600);
    return () => window.clearTimeout(timer);
  }, [pendingJumpTurnId]);

  const recordingForNote = recordingStatus;
  const recordingActive = Boolean(recordingForNote);
  const [optionsOpen, setOptionsOpen] = useState(false);
  const [consentReminderVisible, setConsentReminderVisible] = useState(false);
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>("all");
  // A preference, not a property of the note: someone who reads their notes
  // this way reads all of them this way. Stored under the app's own prefix,
  // and a failure to read it is simply "off" rather than a broken editor.
  const [reading, setReading] = useState(() => {
    try {
      return window.localStorage.getItem(READING_MODE_KEY) === "on";
    } catch {
      return false;
    }
  });

  useEffect(() => {
    try {
      window.localStorage.setItem(READING_MODE_KEY, reading ? "on" : "off");
    } catch {
      // A browser with storage blocked still gets the mode, just not the memory.
    }
  }, [reading]);
  // The source filter is ephemeral view state — reset it when navigating
  // to a different note so it never leaks across transcripts.
  useEffect(() => {
    setSourceFilter("all");
  }, [note.id]);

  // The filter only earns its place when both sources are present — a
  // mic-only voice memo has nothing to switch between. Built on the
  // already-pruned visible list so silent/error-only lanes don't count.
  const hasBothSources = useMemo(() => {
    let mic = false;
    let system = false;
    for (const turn of transcriptTurns) {
      if (sourceKey(turn.source) === "system") system = true;
      else mic = true;
      if (mic && system) return true;
    }
    return false;
  }, [transcriptTurns]);
  const visibleTurns = useMemo(() => {
    if (!hasBothSources || sourceFilter === "all") return transcriptTurns;
    return transcriptTurns.filter((turn) => sourceKey(turn.source) === sourceFilter);
  }, [transcriptTurns, hasBothSources, sourceFilter]);
  const systemAvailability = systemAudioAvailability(sourceReadiness);
  const systemUnsupported = systemAvailability === "unsupported";
  const systemRecoveryAction = sourceReadiness?.sources.find(
    (source) => source.source === "system",
  )?.recoveryAction;
  // Recording the computer is a capability Rust reports
  // (diagnostics::capabilities, true on macOS and Windows); the platform
  // predicate only fills the frame before that answer lands.
  const capabilities = usePlatformCapabilities();
  const showRecordingOptions = capabilities?.systemAudio ?? isMacLikePlatform();
  // Mic denial is sourced from App via the dictation helper, not from
  // sourceReadiness — the Rust cpal-based check can't see TCC denials. It
  // only blocks recording when the chosen mode opens the microphone.
  const micDenied = microphoneBlocked && sourceModeIncludesMicrophone(sourceMode);
  // A warning the person dismissed stays dismissed for that take.
  const [dismissedWarning, setDismissedWarning] = useState<string>();
  const visibleWarning = recordingForNote?.warnings?.find(
    (warning) => `${recordingForNote.sessionId}:${warning.code}` !== dismissedWarning,
  );

  // Auto-close the options panel whenever a recording starts so the
  // shell can transition into the recorder bar cleanly.
  useEffect(() => {
    if (recordingForNote) setOptionsOpen(false);
  }, [recordingForNote]);
  const consentEdgeRef = useRef({ noteId: note.id, recording: false });
  useEffect(() => {
    const prev = consentEdgeRef.current;
    const shouldReveal =
      prev.noteId !== note.id ? recordingActive : recordingActive && !prev.recording;

    consentEdgeRef.current = { noteId: note.id, recording: recordingActive };
    // Undo the ref mutation on cleanup so StrictMode's double-invoke replays
    // the same edge — otherwise the second invoke sees its own write and the
    // reminder never appears in development.
    const restoreEdge = () => {
      consentEdgeRef.current = prev;
    };

    if (!recordingActive) {
      setConsentReminderVisible(false);
      return restoreEdge;
    }

    if (!shouldReveal) return restoreEdge;

    setConsentReminderVisible(false);
    const timer = window.setTimeout(
      () => setConsentReminderVisible(true),
      RECORD_CONSENT_REVEAL_DELAY_MS,
    );
    return () => {
      window.clearTimeout(timer);
      restoreEdge();
    };
  }, [note.id, recordingActive]);

  useEffect(() => {
    if (!consentReminderVisible) return;
    const timer = window.setTimeout(
      () => setConsentReminderVisible(false),
      RECORD_CONSENT_AUTO_HIDE_MS,
    );
    return () => window.clearTimeout(timer);
  }, [consentReminderVisible]);
  const processingStatus = note.processingStalled
    ? null
    : processingStageStatus(note.processingStatus);
  const processingLock = processingStatus !== null;
  const recordButtonDisabled = recordingDisabled;
  const recordOptionsDisabled = processingLock || recordingDisabled;
  // When generation finishes for the note you're looking at, reveal the fresh
  // notes with a top-down wipe instead of letting the text snap in. Only fires
  // on the live processing -> ready edge for this same note — never when
  // opening an already-finished one. `justFinished` is derived during render
  // against the last commit, so the clip lands on the very first ready frame
  // (no chance of painting the notes un-clipped before the wipe starts);
  // `notesRevealing` then holds the class for the rest of the animation.
  const [notesRevealing, setNotesRevealing] = useState(false);
  const revealEdgeRef = useRef({ noteId: note.id, processing: processingLock });
  const justFinished =
    revealEdgeRef.current.noteId === note.id &&
    revealEdgeRef.current.processing &&
    !processingLock &&
    note.processingStatus === "ready";
  useEffect(() => {
    revealEdgeRef.current = { noteId: note.id, processing: processingLock };
    if (justFinished) setNotesRevealing(true);
  }, [note.id, processingLock, note.processingStatus, justFinished]);
  // Hold the class just past the staggered block cascade, then drop it. (The
  // blocks finish at different times, so a timer is cleaner than chasing the
  // last animationend.)
  useEffect(() => {
    if (!notesRevealing) return;
    const timer = window.setTimeout(() => setNotesRevealing(false), 1200);
    return () => window.clearTimeout(timer);
  }, [notesRevealing]);
  const revealingNotes = justFinished || notesRevealing;
  // Shell snaps straight back to idle after stop — the body shimmer
  // covers the "still processing" affordance, and the record button
  // stays disabled via processingLock so nothing can re-trigger.
  const shellState = recordingForNote?.state ?? "idle";
  const processingText = processingMessage(note.processingStatus);
  const transcriptText = transcriptToText(note, liveTranscriptTurns);
  const transcriptCoverageNotice = transcriptCoverageNoticeText(note);
  const showTranscriptProcessing = processingStatus !== null;
  const showLivePreviewWaiting =
    recordingForNote?.livePreviewEnabled === true && liveTranscriptTurns.length === 0;
  // Processing runs in the background and is queued per note, so a recording
  // that's still transcribing/generating no longer blocks starting another —
  // you can stack messages and they process in order. The record button only
  // blocks when the microphone isn't ready; handleStartRecording re-checks on
  // click and silently falls back to mic-only if system audio is denied.
  const queuedRecordings = note.queuedRecordings ?? 0;
  const queuedTooltipId = useId();
  const updatedAtLabel = formatFullDate(note.updatedAt);

  return (
    <article className="note-editor">
      <header className="editor-header">
        <div className="note-overline">
          <span className="note-overline-date">{updatedAtLabel}</span>
          <span className="note-overline-dot" aria-hidden="true" />
          <FolderChip
            folders={folders}
            folderIds={note.folderIds}
            onAssign={onAssignFolder}
            onRemove={onRemoveFolder}
            onCreateAndAssign={onCreateAndAssignFolder}
            onNavigateToFolder={onNavigateToFolder}
            onOpenPicker={onOpenFolderPicker}
            unlisted={unlistedFolderIds}
          />
        </div>
        <input
          className="note-title"
          aria-label={t("Note title")}
          placeholder={t("New note")}
          value={note.title}
          onChange={(event) => onTitleChange(event.currentTarget.value)}
        />
        {/* When the day said what this is: scheduled time and who was
            invited. Absent on every note without an event, which is the
            behaviour the app has always had. */}
        <MeetingBadge scheduledStart={note.scheduledStart} attendees={note.attendees} />
        {/* The view switch and the note's actions share one row. They used to
            be header children of a one-column grid, each on its own line,
            with no screen style at all: a column of grey browser buttons. */}
        <div className="note-header-row">
          <SegmentedControl
            aria-label={t("Note views")}
            value={activeTab}
            options={tabs}
            onValueChange={(value) => onTabChange(value as NoteTab)}
          />
          <div className="note-header-toolbar">
            {/* The spoken recap: the note, read out loud, for the walk home. */}
            <ListenButton
              noteId={note.id}
              content={note.editedContent ?? note.generatedContent ?? ""}
            />
            {/* A note that has been read as shots is a film. The way back to it
                belongs here, on the note, rather than only in the Studio - a
                script is an ordinary note and this is where the user is looking
                at it. */}
            {filmShotCount !== undefined ? (
              <button
                type="button"
                className="note-header-actions ghost-icon-button"
                onClick={() => requestFilmFromNote(note.id)}
                aria-label={t("Open this note's film")}
                title={
                  filmShotCount === 1
                    ? t("This note is a film: 1 shot")
                    : t("This note is a film: {count} shots", { count: filmShotCount })
                }
              >
                <IconClapboard aria-hidden="true" />
              </button>
            ) : null}
            {/* Reading, as opposed to writing. Same document, same file: this
                changes nothing the markdown holds (ADR-0037), only how wide the
                column is and what it is set in. The caret is put away while it is
                on, because a mode called reading that you can type into is two
                modes wearing one name. */}
            <button
              type="button"
              className="note-header-actions ghost-icon-button"
              data-active={reading || undefined}
              onClick={() => setReading((current) => !current)}
              aria-pressed={reading}
              aria-label={reading ? t("Stop reading") : t("Read")}
              title={reading ? t("Back to writing") : t("Read")}
            >
              <IconBookSimple aria-hidden="true" />
            </button>
            <WordProcessorToggle reading={reading} />
            <PageViewToggle />
            {onAskNote ? (
              <button
                type="button"
                className="note-header-actions ghost-icon-button note-ask"
                onClick={onAskNote}
                aria-label={t("Ask this note")}
                title={t("Ask this note")}
              >
                <IconSparkle3 aria-hidden="true" />
              </button>
            ) : null}
            {onShare ? (
              <button
                type="button"
                className="note-header-actions ghost-icon-button note-share"
                onClick={onShare}
                aria-label={t("Share this note")}
                title={t("Share this note")}
              >
                <IconChainLink1 aria-hidden="true" />
              </button>
            ) : null}
            <NoteExportMenu onExport={onExport} />
          </div>
        </div>
      </header>

      <section className="editor-content">
        {recovery ? (
          <NoteRecoveryPrompt
            recovery={recovery}
            onRecover={onRecoverRecording}
            onDiscard={onDiscardRecording}
            disabled={processingLock}
          />
        ) : null}
        {note.processingStatus === "failed" ? (
          <NoteFailureBanner
            errorMessage={note.lastError}
            audioPreserved={!!(note.audio || note.audioSources?.length)}
            onRetry={onRetry}
            onTopUp={onTopUp}
            topUpLabel={topUpLabel}
          />
        ) : note.processingStatus === "stopped" || note.processingStalled ? (
          <ProcessingResumeNotice
            reason={note.processingStatus === "stopped" ? "stopped" : "stalled"}
            audioPreserved={!!(note.audio || note.audioSources?.length)}
            onResume={onRetry}
          />
        ) : null}
        {activeTab === "summary" ? (
          <>
            <NoteSummaryPanel noteId={note.id} onJumpToTime={jumpToTime} />
            {/* A code task from this meeting (lot C8.4): desktop only, and
                only once there is a transcript to read. */}
            {transcriptText && !isMobilePlatform() ? <MeetingTaskPanel noteId={note.id} /> : null}
          </>
        ) : activeTab === "transcription" ? (
          <div className="transcript-view">
            {transcriptText ? (
              <div className="transcript-toolbar">
                {hasBothSources ? (
                  <SegmentedControl
                    className="transcript-source-filter"
                    aria-label={t("Filter transcript by source")}
                    value={sourceFilter}
                    options={SOURCE_FILTERS}
                    onValueChange={setSourceFilter}
                  />
                ) : null}
                <CopyTranscriptButton
                  text={visibleTurns.length ? turnsToText(visibleTurns) : transcriptText}
                />
              </div>
            ) : null}
            {showLivePreviewWaiting ? (
              <div className="transcript-processing" role="status" aria-live="polite">
                <DotSpinner className="transcript-processing-spinner" />
                <span className="transcript-processing-label">
                  {t("Listening for transcript preview...")}
                </span>
              </div>
            ) : showTranscriptProcessing && processingStatus ? (
              <ProcessingProgressIndicator
                noteId={note.id}
                className="transcript-processing-progress"
                status={processingStatus}
                progress={note.processingProgress}
                durationMs={note.durationMs}
              />
            ) : null}
            {transcriptCoverageNotice ? (
              <p className="transcript-coverage-notice">{transcriptCoverageNotice}</p>
            ) : null}
            {visibleTurns.length ? (
              <div className="source-transcripts">
                {visibleTurns.map((transcript) => (
                  <TranscriptTurn
                    key={transcript.id}
                    transcript={transcript}
                    preview={transcript.preview}
                  />
                ))}
              </div>
            ) : note.transcript?.text ? (
              <p>{note.transcript.text}</p>
            ) : showTranscriptProcessing ? null : (
              <div className="transcript-empty">
                <p>
                  {recordingActive
                    ? t("Transcript preview will appear here while you record.")
                    : (processingText ??
                      (note.processingStatus === "failed"
                        ? t("No transcript was produced.")
                        : (note.lastError ?? t("No transcript is available yet."))))}
                </p>
              </div>
            )}
          </div>
        ) : (
          <div className="note-body-stack" data-reading={reading || undefined}>
            <div className={revealingNotes ? "note-reveal-active" : undefined}>
              <NotePreview
                noteId={note.id}
                markdown={content}
                onChange={onContentChange}
                editable={!reading}
                pageTitle={note.title}
                emptyPlaceholder={
                  processingLock
                    ? ""
                    : t(
                        "Hit record to capture a conversation, or just start typing your thoughts here",
                      )
                }
              />
            </div>
            {/* The badge is the whole wait state now — no skeleton, since the
                generated note's shape isn't ours to predict. It clears as the
                notes wipe in above it. */}
            {processingStatus ? (
              <ProcessingProgressIndicator
                noteId={note.id}
                status={processingStatus}
                progress={note.processingProgress}
                durationMs={note.durationMs}
                queuedRecordings={queuedRecordings}
                queuedTooltipId={queuedTooltipId}
              />
            ) : null}
          </div>
        )}
      </section>

      <div className="editor-footer">
        {micDenied && !recordingForNote ? (
          <InlineNotice
            className="record-mic-blocked"
            role="alert"
            aria-label={t("Microphone access required")}
            icon={<IconMicrophoneOff size={14} aria-hidden />}
            body={t("Microphone access is blocked. You can still write notes here.")}
            actions={
              <button type="button" className="btn btn-secondary" onClick={onEnableMicrophone}>
                {t("Enable")}
              </button>
            }
          />
        ) : (
          <div className="record-dock">
            <AnimatePresence>
              {recordingForNote && visibleWarning ? (
                <motion.div
                  key="source-warning"
                  className="record-consent-note"
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1 }}
                  exit={{ opacity: 0 }}
                  transition={{ duration: 0.22, ease: "easeOut" }}
                >
                  <InlineNotice
                    className="record-consent-note-surface record-warning-surface"
                    aria-label={t("Recording source warning")}
                    body={recordingWarningMessage(visibleWarning)}
                    actions={
                      visibleWarning.code === "system_audio_silent" ? (
                        <button
                          type="button"
                          className="btn btn-ghost"
                          onClick={() =>
                            setDismissedWarning(
                              `${recordingForNote.sessionId}:${visibleWarning.code}`,
                            )
                          }
                        >
                          {t("Dismiss")}
                        </button>
                      ) : null
                    }
                  />
                </motion.div>
              ) : recordingForNote && computerFallback ? (
                <motion.div
                  key="computer-fallback"
                  className="record-consent-note"
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1 }}
                  exit={{ opacity: 0 }}
                  transition={{ duration: 0.22, ease: EASE_OUT }}
                >
                  <InlineNotice
                    className="record-consent-note-surface record-warning-surface"
                    aria-label={t("Recording source warning")}
                    body={t(
                      "Only the microphone is recording. The computer's sound is not available right now.",
                    )}
                  />
                </motion.div>
              ) : null}
              {recordingForNote &&
              consentReminderVisible &&
              !visibleWarning &&
              !computerFallback ? (
                <motion.div
                  key="consent"
                  className="record-consent-note"
                  initial={{ opacity: 0 }}
                  animate={{ opacity: 1 }}
                  exit={{ opacity: 0 }}
                  transition={{ duration: 0.22, ease: EASE_OUT }}
                >
                  <InlineNotice
                    className="record-consent-note-surface"
                    aria-label={t("Recording consent reminder")}
                    body={t("Make sure everyone has agreed to be recorded.")}
                    actions={
                      <button
                        type="button"
                        className="btn btn-ghost"
                        onClick={() => setConsentReminderVisible(false)}
                      >
                        {t("Dismiss")}
                      </button>
                    }
                  />
                </motion.div>
              ) : null}
            </AnimatePresence>
            <div
              className="record-shell"
              data-state={shellState}
              data-options-open={
                !recordingForNote && !recordOptionsDisabled && showRecordingOptions && optionsOpen
              }
            >
              {!recordingForNote && !recordOptionsDisabled && showRecordingOptions ? (
                <div
                  className="record-options-panel"
                  data-open={optionsOpen}
                  aria-hidden={!optionsOpen}
                >
                  <div className="record-options-panel-inner">
                    {systemUnsupported ? (
                      <p className="record-options-unsupported">
                        {t("Recording the computer's sound needs macOS 14.2 or later.")}
                      </p>
                    ) : (
                      <SourceModeChoice
                        className="record-options-row record-options-choice"
                        name={`record-source-${note.id}`}
                        value={sourceMode}
                        onChange={onSourceModeChange}
                        availability={systemAvailability}
                        recoveryAction={systemRecoveryAction}
                        onEnableSystemAudio={onEnableSystemAudio}
                      />
                    )}
                  </div>
                </div>
              ) : null}
              <div className="record-stage">
                <AnimatePresence initial={false}>
                  {recordingForNote ? (
                    <motion.div
                      key="recorder"
                      className="record-state record-state-recorder"
                      initial={{ opacity: 0 }}
                      animate={{
                        opacity: 1,
                        transition: {
                          duration: 0.22,
                          delay: 0.14,
                          ease: EASE_OUT,
                        },
                      }}
                      exit={{
                        opacity: 0,
                        transition: {
                          duration: 0.12,
                          ease: EASE_OUT,
                        },
                      }}
                    >
                      <RecorderBar
                        status={recordingForNote}
                        onPause={onPauseRecording}
                        onResume={onResumeRecording}
                        onDone={onFinishRecording}
                      />
                    </motion.div>
                  ) : (
                    <motion.div
                      key="idle"
                      className="record-state record-state-idle"
                      initial={{ opacity: 0 }}
                      animate={{
                        opacity: 1,
                        // Symmetric to the recorder enter — delay the reveal
                        // so the idle pill resolves as the shell finishes
                        // collapsing back, not while it's still wide.
                        transition: {
                          duration: 0.22,
                          delay: 0.12,
                          ease: EASE_OUT,
                        },
                      }}
                      exit={{
                        opacity: 0,
                        transition: {
                          duration: 0.12,
                          ease: EASE_OUT,
                        },
                      }}
                    >
                      <div className="record-idle">
                        <button
                          type="button"
                          className="record-button"
                          aria-label={recordingDisabled ? t("Recording in progress") : t("Record")}
                          title={recordingDisabled ? t("Recording in progress") : t("Record")}
                          disabled={recordButtonDisabled}
                          onClick={onStartRecording}
                        >
                          <IconMicrophone size={20} />
                        </button>
                        {showRecordingOptions && !recordOptionsDisabled ? (
                          <button
                            type="button"
                            className="record-options-trigger"
                            aria-label={t("Recording options")}
                            aria-expanded={optionsOpen}
                            data-rotated={optionsOpen}
                            onClick={() => setOptionsOpen((value) => !value)}
                          >
                            <IconChevronBottom size={16} />
                          </button>
                        ) : null}
                      </div>
                    </motion.div>
                  )}
                </AnimatePresence>
              </div>
            </div>
          </div>
        )}
      </div>
    </article>
  );
}

function FolderChip({
  folders,
  folderIds,
  onAssign,
  onRemove,
  onCreateAndAssign,
  onNavigateToFolder,
  onOpenPicker,
  unlisted,
}: {
  folders: FolderDto[];
  folderIds: string[];
  onAssign: (folderId: string) => void;
  onRemove: (folderId: string) => void;
  onCreateAndAssign: (name: string) => void;
  onNavigateToFolder?: (folderId: string) => void;
  onOpenPicker?: () => void;
  unlisted?: string[];
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const ref = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    function onClick(event: MouseEvent) {
      if (!ref.current?.contains(event.target as Node)) setOpen(false);
    }
    function onKey(event: KeyboardEvent) {
      if (event.key === "Escape") setOpen(false);
    }
    window.addEventListener("mousedown", onClick);
    window.addEventListener("keydown", onKey);
    requestAnimationFrame(() => searchRef.current?.focus());
    return () => {
      window.removeEventListener("mousedown", onClick);
      window.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const currentFolderId = folderIds.find((id) => !unlisted?.includes(id));
  const currentFolder = folders.find((folder) => folder.id === currentFolderId);
  const filtered = useMemo(() => {
    const normalized = query.trim().toLowerCase();
    if (!normalized) return folders;
    return folders.filter((folder) => folder.name.toLowerCase().includes(normalized));
  }, [folders, query]);

  const trimmed = query.trim();
  const exactMatch = folders.some((folder) => folder.name.toLowerCase() === trimmed.toLowerCase());
  const showCreate = trimmed.length > 0 && !exactMatch;

  return (
    <div className="folder-chip-wrap" ref={ref}>
      <button
        type="button"
        className="move-to-folder-trigger"
        data-assigned={currentFolder !== undefined}
        aria-haspopup={onOpenPicker ? "dialog" : "menu"}
        aria-expanded={onOpenPicker ? undefined : open}
        onClick={() => (onOpenPicker ? onOpenPicker() : setOpen((value) => !value))}
      >
        <IconProjects size={14} />
        {currentFolder?.name ?? t("Project")}
      </button>
      {currentFolder && onNavigateToFolder ? (
        <button
          type="button"
          className="move-to-folder-open"
          aria-label={t("Open {name}", { name: currentFolder.name })}
          title={t("Open {name}", { name: currentFolder.name })}
          onClick={() => {
            setOpen(false);
            onNavigateToFolder(currentFolder.id);
          }}
        >
          <IconChevronRightSmall size={13} />
        </button>
      ) : null}
      {open ? (
        <div className="move-to-folder-popover" role="menu">
          <div className="move-to-folder-search">
            <IconMagnifyingGlass size={13} />
            <input
              ref={searchRef}
              type="search"
              placeholder={t("Search or create project")}
              value={query}
              onChange={(event) => setQuery(event.currentTarget.value)}
              onKeyDown={(event) => {
                if (event.key === "Enter" && showCreate) {
                  event.preventDefault();
                  onCreateAndAssign(trimmed);
                  setOpen(false);
                }
              }}
            />
          </div>
          {showCreate ? (
            <>
              <button
                type="button"
                className="move-to-folder-create"
                onClick={() => {
                  onCreateAndAssign(trimmed);
                  setOpen(false);
                }}
              >
                <IconPlusMedium size={14} />
                <span className="move-to-folder-item-name">
                  {t("Create “{trimmed}”", { trimmed })}
                </span>
                <span aria-hidden />
              </button>
              <div className="move-to-folder-divider" aria-hidden />
            </>
          ) : null}
          <div className="move-to-folder-list">
            {filtered.length > 0 ? (
              filtered.map((folder) => {
                const isAssigned = folder.id === currentFolderId;
                return (
                  <button
                    key={folder.id}
                    type="button"
                    role="menuitemcheckbox"
                    aria-checked={isAssigned}
                    className="move-to-folder-item"
                    onClick={() => (isAssigned ? onRemove(folder.id) : onAssign(folder.id))}
                  >
                    <IconProjects size={14} />
                    <span className="move-to-folder-item-name">{folder.name}</span>
                    <span className="move-to-folder-item-check" aria-hidden>
                      {isAssigned ? <IconCheckmark1 size={12} /> : null}
                    </span>
                  </button>
                );
              })
            ) : trimmed.length === 0 ? (
              <p className="move-to-folder-empty">{t("No projects yet.")}</p>
            ) : null}
          </div>
        </div>
      ) : null}
    </div>
  );
}

function processingMessage(status: NoteDto["processingStatus"]): string | null {
  switch (status) {
    case "validating":
      return t("Preparing the audio...");
    case "transcribing":
      return t("Transcribing the recording...");
    case "generating":
      return t("Writing your notes...");
    default:
      return null;
  }
}

function turnsToText(turns: RenderedTranscriptTurn[]): string {
  return turns
    .filter((turn) => turn.text.trim())
    .map((turn) => {
      const meta = formatTurnTime(turn.startMs, turn.endMs)
        ? `${sourceLabel(turn.source)} ${formatTurnTime(turn.startMs, turn.endMs)}`
        : sourceLabel(turn.source);
      return `${meta}\n${turn.text}`;
    })
    .join("\n\n");
}

function transcriptToText(note: NoteDto, liveTurns: RenderedTranscriptTurn[] = []): string {
  const sourceTurns = orderedVisibleSourceTranscripts(note);
  if (sourceTurns.length || liveTurns.length) {
    return turnsToText(
      [...sourceTurns, ...liveTurns]
        .map((turn, index) => ({ turn, index }))
        .sort(compareSourceTranscriptOrder)
        .map(({ turn }) => turn),
    );
  }
  return note.transcript?.text ?? "";
}

function transcriptCoverageNoticeText(note: NoteDto): string | null {
  const coverage = note.transcriptCoverage;
  if (!coverage?.warning) return null;
  const detectedSpeechMs = Math.max(0, coverage.detectedSpeechMs);
  const transcribedMs = Math.max(0, coverage.transcribedMs);
  const missingMs = Math.max(0, detectedSpeechMs - transcribedMs);
  const missingMinutes = Math.max(1, Math.floor(missingMs / 60_000));
  const detectedMinutes = Math.max(1, Math.floor(detectedSpeechMs / 60_000));
  return `Parts of this recording could not be transcribed. About ${missingMinutes} of ${detectedMinutes} minutes of detected speech are missing from this transcript.`;
}

function orderedVisibleSourceTranscripts(note: NoteDto): RenderedTranscriptTurn[] {
  return (note.sourceTranscripts ?? [])
    .filter((turn) => {
      if (turn.text.trim()) return true;
      return Boolean(turn.lastError);
    })
    .map((turn, index) => ({ turn, index }))
    .sort(compareSourceTranscriptOrder)
    .map(({ turn }) => turn);
}

function liveTranscriptEventToTurn(event: LiveTranscriptEventDto): RenderedTranscriptTurn {
  return {
    id: `live-${event.sessionId}-${event.source}-${event.segmentId}`,
    text: event.text,
    sourceMode: event.sourceMode,
    source: event.source,
    startMs: event.startMs,
    endMs: event.endMs,
    turnIndex: undefined,
    language: event.language,
    status: "running",
    preview: true,
    stability: event.stability,
  };
}

function compareSourceTranscriptOrder(
  left: { turn: RenderedTranscriptTurn; index: number },
  right: { turn: RenderedTranscriptTurn; index: number },
) {
  const turnIndexOrder = compareOptionalNumber(left.turn.turnIndex, right.turn.turnIndex);
  if (turnIndexOrder !== 0) return turnIndexOrder;

  const startOrder = compareOptionalNumber(left.turn.startMs, right.turn.startMs);
  if (startOrder !== 0) return startOrder;

  const endOrder = compareOptionalNumber(left.turn.endMs, right.turn.endMs);
  if (endOrder !== 0) return endOrder;

  return left.index - right.index;
}

function compareOptionalNumber(left?: number, right?: number) {
  if (left === undefined && right === undefined) return 0;
  if (left === undefined) return 1;
  if (right === undefined) return -1;
  return left - right;
}

/** A single conversation turn in the Transcription tab. Mirrors the dictation
 * history row language: a source glyph, a light meta line, and the transcript
 * text — copy reveals on hover, long turns clamp to a "Show more" toggle. */
function TranscriptTurn({
  transcript,
  preview = false,
}: {
  transcript: RenderedTranscriptTurn;
  preview?: boolean;
}) {
  const textRef = useRef<HTMLParagraphElement>(null);
  const [copied, setCopied] = useState(false);
  const [expanded, setExpanded] = useState(false);
  const [clamped, setClamped] = useState(false);

  const isSystem = transcript.source === "system";
  const turnTime = formatTurnTime(transcript.startMs, transcript.endMs);
  const hasText = transcript.text.trim().length > 0;
  // Every turn is copyable — a turn where nothing was said still carries
  // its error ("No speech detected…"), which is worth being able to grab.
  // The error is run through userFacingFailureMessage so raw provider codes
  // never reach the clipboard (or the card below).
  const errorMessage = sourceTurnFailureMessage(transcript.lastError);
  const copyValue = hasText ? transcript.text : errorMessage;
  const canCopy = copyValue.trim().length > 0;

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1600);
    return () => window.clearTimeout(timer);
  }, [copied]);

  // Measure whether the collapsed text overflows its line clamp so the
  // "Show more" toggle only appears when there's hidden content.
  useEffect(() => {
    const el = textRef.current;
    if (!el || expanded) return;
    const measure = () => setClamped(el.scrollHeight - el.clientHeight > 1);
    measure();
    if (typeof ResizeObserver === "undefined") {
      window.addEventListener("resize", measure);
      return () => window.removeEventListener("resize", measure);
    }
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [transcript.text, expanded]);

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(copyValue);
      setCopied(true);
    } catch {
      // Clipboard can fail in restricted contexts; stay silent.
    }
  }

  return (
    <article
      className="transcript-turn"
      data-source={isSystem ? "system" : "microphone"}
      data-turn-id={transcript.id}
    >
      <span className="transcript-turn-icon" aria-hidden>
        {isSystem ? <IconVolumeFull size={14} /> : <IconMicrophoneLine size={14} />}
      </span>
      <div className="transcript-turn-body">
        <div className="transcript-turn-meta">
          <span className="transcript-turn-source">{sourceLabel(transcript.source)}</span>
          {turnTime ? <time>{turnTime}</time> : null}
          {preview ? <span className="transcript-turn-preview">{t("Live preview")}</span> : null}
        </div>
        {hasText ? (
          <p ref={textRef} className="transcript-turn-text" data-expanded={expanded || undefined}>
            {transcript.text}
          </p>
        ) : null}
        {clamped || expanded ? (
          <button
            type="button"
            className="transcript-turn-more"
            onClick={() => setExpanded((value) => !value)}
          >
            {expanded ? t("Show less") : t("Show more")}
          </button>
        ) : null}
        {errorMessage ? <p className="source-transcript-error">{errorMessage}</p> : null}
      </div>
      {canCopy ? (
        <button
          type="button"
          className="transcript-turn-copy"
          data-copied={copied || undefined}
          aria-label={copied ? t("Copied") : t("Copy turn")}
          title={copied ? t("Copied") : t("Copy")}
          onClick={() => void handleCopy()}
        >
          {copied ? <IconCheckmark1 size={14} /> : <IconClipboard size={14} />}
        </button>
      ) : null}
    </article>
  );
}

function sourceTurnFailureMessage(message?: string) {
  if (message && isInvalidJuneResponseMessage(message)) {
    return "Audio for this part could not be transcribed.";
  }
  return userFacingFailureMessage(message) ?? "";
}

function CopyTranscriptButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1600);
    return () => window.clearTimeout(timer);
  }, [copied]);

  async function handleCopy() {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
    } catch {
      // Clipboard API can fail in restricted contexts; stay silent
      // rather than nag — the user can retry.
    }
  }

  return (
    <button
      type="button"
      className="transcript-copy"
      onClick={() => void handleCopy()}
      data-copied={copied || undefined}
      aria-label={copied ? t("Transcript copied") : t("Copy transcript")}
      title={copied ? t("Copied") : t("Copy transcript")}
    >
      {copied ? <IconCheckmark1 size={14} /> : <IconClipboard size={14} />}
      {copied ? t("Copied") : t("Copy")}
    </button>
  );
}

function formatFullDate(value: string) {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return "Today";
  return new Intl.DateTimeFormat(intlLocale(), {
    weekday: "short",
    month: "short",
    day: "numeric",
  }).format(date);
}
