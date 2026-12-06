// The pictures made once for the composer's recipes, shipped with the app
// and shown where a recipe is offered as a card (the Studio home's mosaic).

const COMPOSE_COVERS = import.meta.glob("../../../assets/compose-covers/*.webp", {
  eager: true,
  import: "default",
  query: "?url",
}) as Record<string, string>;

/** The shipped cover of a recipe, by its pack id. */
export function composeCover(packId: string): string | undefined {
  return COMPOSE_COVERS[`../../../assets/compose-covers/${packId}.webp`];
}
