import type { ComponentType } from "react";

/**
 * The team's one place in the Code space (lot C7.6). The team's surface
 * arrives with the P7 stack: until it is merged there is nothing to show, and
 * nothing is drawn in its place. Wiring it is one assignment here.
 */
export const CODE_SPACE_TEAM: ComponentType | null = null;

export function CodeSpaceTeam() {
  const Entry = CODE_SPACE_TEAM;
  return Entry ? <Entry /> : null;
}
