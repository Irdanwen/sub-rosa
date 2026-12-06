-- Images of a note (ADR-0171)
-- The picture itself is a file in the note-assets folder of the app data,
-- named by a UUID derived from its bytes plus its extension, and a note cites
-- it as note-asset:<that name> in its markdown. Nothing here is needed to show
-- it: the markdown is what says which notes use which picture.
--
-- note_assets is the record that travels with the account, one row per time a
-- device put the file in the account (its own random id, so a picture taken
-- out and put back is a new object rather than a fight with its tombstone).
-- The file lane carries the bytes under it, source kind note.
CREATE TABLE IF NOT EXISTS note_assets (
  id TEXT PRIMARY KEY,
  file_name TEXT NOT NULL,
  format TEXT NOT NULL,
  bytes INTEGER NOT NULL,
  created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_note_assets_file ON note_assets(file_name);

-- A picture no note on this device cites, and since when. Local only: it is
-- removed seven days after the first time it was found uncited, so a note on
-- its way from another device, or one still waiting in a conflict, has time
-- to arrive and cite it again.
CREATE TABLE IF NOT EXISTS note_asset_orphans (
  file_name TEXT PRIMARY KEY,
  since TEXT NOT NULL
);
