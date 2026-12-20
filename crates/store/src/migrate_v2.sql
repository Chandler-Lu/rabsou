-- SPDX-License-Identifier: AGPL-3.0-only
-- 在 Writer 的建库事务中执行，保留已有文件、正文和索引序号。
ALTER TABLE files ADD COLUMN container_id INTEGER REFERENCES files(id) ON DELETE CASCADE;
CREATE INDEX IF NOT EXISTS files_container ON files(container_id) WHERE container_id IS NOT NULL;
ALTER TABLE roots ADD COLUMN archives INTEGER NOT NULL DEFAULT 0 CHECK (archives IN (0, 1));
UPDATE meta SET value = '2' WHERE key = 'schema_version';
