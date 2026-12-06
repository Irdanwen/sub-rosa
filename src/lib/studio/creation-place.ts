// The project a creation panel makes for (ADR-0170). The desks' screens are
// drawn the same way on a desk and in a project's creation space; what
// changes is read from here: the desk lays itself out as the space's left
// panel, the send button becomes a full-width Generate with its price, and
// what a render makes is filed into the project. Outside a creation space
// there is no context, and every screen behaves as it always has.

import { createContext, useContext } from "react";

export interface CreationPlace {
  /** This space, for as long as it is open: what its renders in flight are
   * counted under, since its project may get its id mid-render. */
  key: string;
  /** The project's id, made on demand: an "Untitled project" space has none
   * until its first render needs one. `undefined` when it cannot be made,
   * which costs the render its filing, never the render. */
  project: () => Promise<string | undefined>;
  /** Files a file that was just saved into the project. Never throws: the
   * file is in the gallery whatever happens here, and the space says so. */
  file: (artifactId: string) => Promise<void>;
  /** How the screens draw themselves in it: the desktop's left panel (the
   * default), or the phone's dock, which files the same way but keeps its
   * own send button and draws no wand. */
  layout?: "panel" | "dock";
}

export const CreationContext = createContext<CreationPlace | null>(null);

/** The creation space this screen is drawn in, if any. */
export function useCreationPlace(): CreationPlace | null {
  return useContext(CreationContext);
}

/** Where the panel wants its Generate: at the foot of the panel, under the
 * settings, rather than in the prompt's card. Set by the panel a desk draws
 * itself as; `null` on a desk, and while the panel is mounting. */
export const CreationSendSlot = createContext<HTMLElement | null>(null);

export function useCreationSendSlot(): HTMLElement | null {
  return useContext(CreationSendSlot);
}

/** Said when a file joins or leaves a project's media outside a job's own
 * event (a synchronous render filed, an import), so the media reloads. */
export const STUDIO_MEDIA_CHANGED_EVENT = "subrosa:studio-media-changed";
