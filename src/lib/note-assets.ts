import { invoke } from "@tauri-apps/api/core";
import { mediaSchemeBase } from "./artifact-media";

/**
 * Images of a note (ADR-0171).
 *
 * A note names an image `note-asset:<id>` in its markdown, and the id is all
 * it ever stores: a UUID derived from the picture's bytes, plus its
 * extension. The file sits in the app's data folder under that name, so the
 * reference survives an iOS reinstall moving the container, two notes holding
 * the same picture share one file, and a device that has not received it yet
 * can say so instead of showing a broken image.
 *
 * The webview reads the file through the `subrosa-media:` scheme the CSP
 * already allows (`/note-asset/<id>`), which serves nothing but a well-formed
 * id from that one folder.
 */

/** What an import hands back: the id to write into the note. */
export type NoteAsset = {
  id: string;
  /** Pixel size, when the picture could be measured. */
  width: number | null;
  height: number | null;
};

/** The URL an `<img>` loads an image of the note from. */
export function noteAssetUrl(id: string): string {
  return `${mediaSchemeBase()}note-asset/${encodeURIComponent(id)}`;
}

/** Opens the system picker and keeps the chosen picture. `null` when the
 * person closed the picker without choosing. */
export function importNoteAssetFromPicker(): Promise<NoteAsset | null> {
  return invoke<NoteAsset | null>("note_asset_pick_file");
}

/** Keeps a picture pasted or dropped into the note, given as base64. */
export function importNoteAssetBytes(base64: string): Promise<NoteAsset> {
  return invoke<NoteAsset>("note_asset_import_bytes", { data: base64 });
}

/** Keeps a copy of a Studio gallery picture, named by its file name. The copy
 * is the note's: deleting it from the gallery leaves the note whole. */
export function importNoteAssetFromGallery(fileName: string): Promise<NoteAsset> {
  return invoke<NoteAsset>("note_asset_import_artifact", { fileName });
}
