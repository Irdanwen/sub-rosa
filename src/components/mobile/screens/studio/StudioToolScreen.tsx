// The tools that start from a picture rather than a prompt, on the phone
// (ADR-0170): retouch, compose and try-on. They were sub-modes of the old
// Studio tab's image form; like the desktop, they now start from the home's
// "Go straight to", from the viewer, and, for compose, from a recipe of the
// home's mosaic. Each opens on where its picture comes from: the photo
// library, the camera, or the Studio's own pictures.

import { useMemo } from "react";
import type { StudioNav } from "../../../../app/mobile/nav";
import { t } from "../../../../lib/i18n";
import { composePacks, customPack } from "../../../../lib/studio/compose/packs";
import { TryOnPanel } from "../../../studio/TryOnPanel";
import { StackHeader } from "../../StackHeader";
import { RetouchLauncher } from "./RetouchLauncher";
import { useStudioArtifacts } from "./useStudioArtifacts";
import "../../../studio/stage/stage.css";
import "./studio-places.css";

export function StudioToolScreen({
  tool,
  recipeId,
  nav,
}: {
  tool: "retouch" | "compose" | "tryon";
  recipeId?: string;
  nav: StudioNav;
}) {
  const { artifacts, refresh } = useStudioArtifacts();
  const images = useMemo(
    () => (artifacts ?? []).filter((artifact) => artifact.kind === "image"),
    [artifacts],
  );
  const recipe = recipeId
    ? [...composePacks(), customPack("")].find((pack) => pack.id === recipeId)
    : undefined;
  const title =
    tool === "retouch" ? t("Retouch") : tool === "compose" ? t("Compose") : t("Try it on");
  return (
    <div className="mobile-screen-root mobile-studio-stage stage studio-scope">
      <StackHeader title={title} onBack={nav.back} backLabel={t("Studio")} />
      <div className="mobile-settings-scroll mobile-studio-form">
        {tool === "tryon" ? (
          <TryOnPanel onDone={refresh} />
        ) : (
          <RetouchLauncher
            galleryImages={images}
            purpose={tool}
            recipeName={recipe?.label}
            onPick={
              tool === "compose"
                ? (artifactId) =>
                    nav.push({ view: "studio-compose", artifactId, recipeId: recipe?.id })
                : undefined
            }
          />
        )}
      </div>
    </div>
  );
}
