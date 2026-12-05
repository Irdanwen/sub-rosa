-- The Studio project a queued render belongs to (ADR-0170).
-- Written when the render is queued and read when its file lands, so Rust
-- files the file into its project even if the webview never comes back.
-- Nullable: older rows, and renders queued outside a project, have none.
--
-- Then a one-time pass copies each project document's artifactIds into the
-- gallery metadata's project_ids, where a file's membership lives from now
-- on. It is a union, so running it again changes nothing, and no project
-- document is rewritten. A document whose artifactIds is not an array is
-- left alone.
--
-- NOTE: run_migrations naively splits this file on the semicolon character,
-- so no comment here may contain one.
ALTER TABLE media_jobs ADD COLUMN project_id TEXT;

INSERT OR IGNORE INTO studio_artifact_metadata (id, title, project_ids)
SELECT DISTINCT member.value, '', '[]'
FROM studio_projects AS project, json_each(project.document, '$.artifactIds') AS member
WHERE json_type(project.document, '$.artifactIds') = 'array' AND member.type = 'text';

UPDATE studio_artifact_metadata
SET project_ids = (
  SELECT json_group_array(project_id) FROM (
    SELECT value AS project_id FROM json_each(studio_artifact_metadata.project_ids)
    UNION
    SELECT project.id FROM studio_projects AS project, json_each(project.document, '$.artifactIds') AS member
    WHERE json_type(project.document, '$.artifactIds') = 'array'
      AND member.type = 'text'
      AND member.value = studio_artifact_metadata.id
    ORDER BY 1
  )
)
WHERE id IN (
  SELECT member.value
  FROM studio_projects AS project, json_each(project.document, '$.artifactIds') AS member
  WHERE json_type(project.document, '$.artifactIds') = 'array' AND member.type = 'text'
);
