// The screen of each Studio place pushed over the home (ADR-0170), so the
// shell names one component for all of them.

import type { StudioNav, StudioRoute } from "../../../../app/mobile/nav";
import { StudioAppsScreen } from "./StudioAppsScreen";
import { StudioMediaScreen } from "./StudioMediaScreen";
import { StudioProjectScreen } from "./StudioProjectScreen";
import { StudioProjectsScreen } from "./StudioProjectsScreen";
import { StudioToolScreen } from "./StudioToolScreen";

export function StudioPlaceScreen({ route, nav }: { route: StudioRoute; nav: StudioNav }) {
  switch (route.view) {
    case "studio-projects":
      return <StudioProjectsScreen nav={nav} />;
    case "studio-project":
      return <StudioProjectScreen projectId={route.projectId} mode={route.mode} nav={nav} />;
    case "studio-media":
      return <StudioMediaScreen key={route.projectId} projectId={route.projectId} nav={nav} />;
    case "studio-gallery":
      return <StudioMediaScreen nav={nav} />;
    case "studio-apps":
      return <StudioAppsScreen templateId={route.templateId} nav={nav} />;
    case "studio-pick":
      return <StudioToolScreen tool={route.tool} recipeId={route.recipeId} nav={nav} />;
    case "studio-tryon":
      return <StudioToolScreen tool="tryon" nav={nav} />;
  }
}
