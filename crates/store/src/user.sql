-- SPDX-License-Identifier: AGPL-3.0-only
BEGIN IMMEDIATE;
PRAGMA user_version = 1;

CREATE TABLE IF NOT EXISTS searches (
  id          INTEGER PRIMARY KEY,
  spec        TEXT    NOT NULL,             -- JSON：SearchSpec，见“接口”一节
  spec_hash   BLOB    NOT NULL,             -- BLAKE3(规范化后的 spec)，32 字节
  project_id  INTEGER NOT NULL DEFAULT 0,   -- 发起时的项目；0 表示与项目无关
  name        TEXT,                         -- 非空即“保存的搜索”
  saved_at    INTEGER,                      -- Unix 毫秒，下同
  last_used   INTEGER NOT NULL,
  use_count   INTEGER NOT NULL DEFAULT 1,
  last_total  INTEGER,                      -- 上次结果数，只用于显示
  UNIQUE (spec_hash, project_id)
) STRICT;
CREATE INDEX IF NOT EXISTS searches_recent ON searches(last_used DESC) WHERE name IS NULL;

CREATE TABLE IF NOT EXISTS synonyms (
  id       INTEGER PRIMARY KEY,
  terms    TEXT    NOT NULL,                -- JSON 数组，2 到 16 个词，已做 NFC
  enabled  INTEGER NOT NULL DEFAULT 1,
  note     TEXT,
  updated  INTEGER NOT NULL
) STRICT;
COMMIT;
