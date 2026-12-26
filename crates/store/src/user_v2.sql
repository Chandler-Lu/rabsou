-- SPDX-License-Identifier: AGPL-3.0-only
BEGIN IMMEDIATE;
PRAGMA user_version = 2;

CREATE TABLE IF NOT EXISTS evidence (
  id          INTEGER PRIMARY KEY,
  project_id  INTEGER NOT NULL,
  file_id     INTEGER NOT NULL,
  text_id     INTEGER NOT NULL,
  seq         INTEGER NOT NULL,
  start       INTEGER NOT NULL,
  "end"       INTEGER NOT NULL CHECK ("end" > start),
  name        TEXT    NOT NULL,
  rel_path    TEXT    NOT NULL,
  location    TEXT    NOT NULL,
  quote       TEXT    NOT NULL CHECK (length(quote) BETWEEN 1 AND 2000),
  note        TEXT,
  origin      TEXT    NOT NULL CHECK (origin IN ('answer', 'preview', 'table', 'compare')),
  question    TEXT,
  ord         REAL    NOT NULL,
  created     INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS evidence_project ON evidence(project_id, ord);

CREATE TABLE IF NOT EXISTS extract_templates (
  id       INTEGER PRIMARY KEY,
  name     TEXT    NOT NULL UNIQUE,
  fields   TEXT    NOT NULL,
  updated  INTEGER NOT NULL
) STRICT;
COMMIT;
