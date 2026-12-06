-- The Studio project a queued render belongs to (ADR-0170).
-- Written when the render is queued and read when its file lands, so Rust
-- files the file into its project even if the webview never comes back.
-- Nullable: older rows, and renders queued outside a project, have none.
--
-- Then a one-time pass copies each project document's artifactIds into the
-- gallery metadata's project_ids, where a file's membership lives from now
-- on. It is a union, so running it again changes nothing, and no project
-- document is rewritten. A document whose artifactIds is not an array is
-- left alone, and so is a document or a project_ids that does not parse as
-- JSON (a migration that fails stops the app from opening, a stale
-- membership does not).
--
-- NOTE: run_migrations naively splits this file on the semicolon character,
-- so no comment here may contain one.
ALTER TABLE media_jobs ADD COLUMN project_id TEXT;

WITH member AS (
  SELECT project.id AS project_id, entry.value AS artifact_id
  FROM studio_projects AS project, json_each(
    CASE WHEN json_valid(project.document) THEN
      CASE WHEN json_type(project.document, '$.artifactIds') = 'array'
        THEN json_extract(project.document, '$.artifactIds') ELSE '[]' END
    ELSE '[]' END
  ) AS entry
  WHERE entry.type = 'text'
)
INSERT OR IGNORE INTO studio_artifact_metadata (id, title, project_ids)
SELECT DISTINCT artifact_id, '', '[]' FROM member;

WITH member AS (
  SELECT project.id AS project_id, entry.value AS artifact_id
  FROM studio_projects AS project, json_each(
    CASE WHEN json_valid(project.document) THEN
      CASE WHEN json_type(project.document, '$.artifactIds') = 'array'
        THEN json_extract(project.document, '$.artifactIds') ELSE '[]' END
    ELSE '[]' END
  ) AS entry
  WHERE entry.type = 'text'
)
UPDATE studio_artifact_metadata
SET project_ids = (
  SELECT json_group_array(project_id) FROM (
    SELECT value AS project_id FROM json_each(studio_artifact_metadata.project_ids)
    UNION
    SELECT member.project_id FROM member WHERE member.artifact_id = studio_artifact_metadata.id
    ORDER BY 1
  )
)
WHERE id IN (SELECT artifact_id FROM member)
  AND CASE WHEN json_valid(project_ids) THEN json_type(project_ids) = 'array' ELSE 0 END;
