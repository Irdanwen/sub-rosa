// The Compose tab: the picker until an image is chosen, then the composer.

import { useCallback, useEffect, useState } from "react";
import { listArtifacts } from "../../../lib/studio/artifacts";
import { composePacks, customPack } from "../../../lib/studio/compose/packs";
import type { MediaCatalog, StudioArtifact } from "../../../lib/studio/types";
import { MediaViewer } from "../MediaViewer";
import { RetouchPicker } from "../retouch/RetouchPicker";
import { ComposeWorkspace } from "./ComposeWorkspace";

export function ComposeStudio({
  catalog,
  pendingArtifactId,
  onPendingApplied,
  pendingRecipeId,
  onPendingRecipeApplied,
}: {
  catalog: MediaCatalog;
  /** An image another surface asked to compose from; consumed once. */
  pendingArtifactId?: string;
  onPendingApplied?: () => void;
  /** A recipe the home's mosaic asked for; it waits for the image. */
  pendingRecipeId?: string;
  onPendingRecipeApplied?: () => void;
}) {
  const [source, setSource] = useState<StudioArtifact>();
  const [recipeId, setRecipeId] = useState<string>();
  useEffect(() => {
    if (!pendingRecipeId) return;
    setRecipeId(pendingRecipeId);
    // A recipe asked for is a fresh start: the image comes after it.
    setSource(undefined);
    onPendingRecipeApplied?.();
  }, [pendingRecipeId, onPendingRecipeApplied]);
  const recipe = recipeId
    ? [...composePacks(), customPack("")].find((pack) => pack.id === recipeId)
    : undefined;
  const [viewing, setViewing] = useState<{ items: StudioArtifact[]; index: number }>();

  useEffect(() => {
    if (!pendingArtifactId) return;
    // An image handed over from elsewhere starts the composer afresh: a
    // recipe picked on the home earlier does not ride along.
    setRecipeId(undefined);
    let cancelled = false;
    void listArtifacts("image")
      .then((images) => {
        if (cancelled) return;
        const artifact = images.find((image) => image.id === pendingArtifactId);
        if (artifact) setSource(artifact);
      })
      .finally(() => {
        if (!cancelled) onPendingApplied?.();
      });
    return () => {
      cancelled = true;
    };
  }, [pendingArtifactId, onPendingApplied]);

  const open = useCallback((artifact: StudioArtifact, results: StudioArtifact[]) => {
    setViewing({ items: results, index: Math.max(0, results.indexOf(artifact)) });
  }, []);

  if (!source) {
    return <RetouchPicker onOpen={setSource} purpose="compose" recipeName={recipe?.label} />;
  }
  return (
    <>
      <ComposeWorkspace
        key={source.id}
        catalog={catalog}
        source={source}
        initialPackId={recipe?.id}
        layout="desktop"
        onChangeSource={() => setSource(undefined)}
        onOpenResult={open}
      />
      {viewing ? (
        <MediaViewer
          items={viewing.items.map((artifact) => ({ artifact }))}
          index={viewing.index}
          onIndex={(index) => setViewing({ ...viewing, index })}
          onClose={() => setViewing(undefined)}
        />
      ) : null}
    </>
  );
}
