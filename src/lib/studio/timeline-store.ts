// The project a timeline is editing, and every write to it, in order.
//
// Two kinds of write touch a project while it is being cut: the montage
// itself, saved against the revision it was read at, and filing a file into
// the project (an import, an export, a clip from the gallery), which takes a
// revision of its own because it also writes `artifactIds` (ADR-0170). Run
// side by side, the second makes the first a conflict. So both go through one
// queue, a filing re-reads the project before the next save, and edits made
// while a write runs are folded into the next save rather than each sent.

import type { EditorDocument } from "./editor/document";
import { getProject, type StudioProject, saveProject } from "./projects";

/** Files an artifact into a project: what the creation space does. */
export type FileIntoProject = (
  artifactId: string,
  project: { id: string; name: string },
) => Promise<unknown>;

function isConflict(cause: unknown): boolean {
  return String(cause instanceof Error ? cause.message : cause).includes("studio_project_conflict");
}

export class TimelineStore {
  private project: StudioProject;
  private revision: number;
  private dirty = false;
  private queue: Promise<void> = Promise.resolve();
  private readonly listeners = new Set<(project: StudioProject) => void>();

  constructor(
    project: StudioProject,
    private readonly fileInto: FileIntoProject,
  ) {
    this.project = project;
    this.revision = project.revision;
  }

  get current(): StudioProject {
    return this.project;
  }

  subscribe(listener: (project: StudioProject) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private publish() {
    for (const listener of this.listeners) listener(this.project);
  }

  private run(step: () => Promise<void>): Promise<void> {
    const next = this.queue.then(step);
    this.queue = next.catch(() => undefined);
    return next;
  }

  /** Change the montage. Shown at once, saved in turn. */
  setTimeline(timeline: EditorDocument): Promise<void> {
    this.project = { ...this.project, document: { ...this.project.document, timeline } };
    this.dirty = true;
    this.publish();
    return this.run(() => this.saveIfDirty());
  }

  /**
   * Another writer moved the project on (filing elsewhere, a synced device):
   * the rest of the document is theirs, the montage is the one on screen.
   */
  private async adoptStored() {
    const stored = await getProject(this.project.id);
    if (!stored) throw new Error("studio_project_not_found");
    this.revision = stored.revision;
    this.project = {
      ...stored,
      document: { ...stored.document, timeline: this.project.document.timeline },
    };
    this.publish();
  }

  private async saveIfDirty(retried = false): Promise<void> {
    if (!this.dirty) return;
    this.dirty = false;
    try {
      const saved = await saveProject(structuredClone(this.project), this.revision);
      this.revision = saved.revision;
    } catch (cause) {
      // A later edit, or the next filing, retries with the whole montage.
      this.dirty = true;
      if (retried || !isConflict(cause)) throw cause;
      await this.adoptStored();
      await this.saveIfDirty(true);
    }
  }

  /** File artifacts into the project, after the montage is saved, and read
   * the project back: filing takes a revision. */
  file(artifactIds: readonly string[]): Promise<void> {
    return this.run(async () => {
      await this.saveIfDirty();
      for (const id of artifactIds)
        await this.fileInto(id, { id: this.project.id, name: this.project.name });
      await this.adoptStored();
      await this.saveIfDirty();
    });
  }

  /** Wait for every write asked so far. */
  flush(): Promise<void> {
    return this.run(() => this.saveIfDirty());
  }
}
