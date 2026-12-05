import type { ComponentType } from "react";
import { TeamSpaceEntry } from "../code/team/TeamSpaceEntry";

/**
 * The team's one place in the Code space (lot C7.6). Wired to the team's
 * surface with the P7 stack (ADR-0153, addendum 2026-12-05): what this
 * window's team turns are doing now, and nothing while none is asked of it.
 */
export const CODE_SPACE_TEAM: ComponentType | null = TeamSpaceEntry;

export function CodeSpaceTeam() {
  const Entry = CODE_SPACE_TEAM;
  return Entry ? <Entry /> : null;
}
