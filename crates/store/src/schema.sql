-- SPDX-License-Identifier: AGPL-3.0-only
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
-- 初始行：schema_version='1'，commit_seq='0'，norm_version='1'

CREATE TABLE IF NOT EXISTS volumes (
  id          INTEGER PRIMARY KEY,
  uid         TEXT NOT NULL UNIQUE,            -- 卷 UUID；网络盘用规范化后的共享地址
  kind        TEXT NOT NULL CHECK (kind IN ('internal','removable','network')),
  label       TEXT NOT NULL,
  mount_path  TEXT,                            -- 离线时为 NULL
  last_seen   INTEGER NOT NULL                 -- Unix 毫秒，下同
) STRICT;

CREATE TABLE IF NOT EXISTS roots (                           -- 用户添加的文件夹
  id          INTEGER PRIMARY KEY,
  volume_id   INTEGER NOT NULL REFERENCES volumes(id),
  rel_path    TEXT NOT NULL,                   -- 相对卷根，用 '/' 分隔
  excludes    TEXT NOT NULL DEFAULT '[]',      -- JSON 数组，glob
  egress      TEXT NOT NULL DEFAULT 'inherit' CHECK (egress IN ('inherit','auto','manual','off')),
  local_ocr   INTEGER NOT NULL DEFAULT 1,
  semantic    INTEGER NOT NULL DEFAULT 0,
  added_at    INTEGER NOT NULL,
  UNIQUE (volume_id, rel_path)
) STRICT;

CREATE TABLE IF NOT EXISTS texts (                           -- 一份不同的内容一行，重复文件共用
  id             INTEGER PRIMARY KEY,
  content_hash   BLOB NOT NULL,                -- 原文件的 BLAKE3，32 字节
  parser         TEXT NOT NULL,                -- 'pdf'、'office'、'plain' 等
  parser_version INTEGER NOT NULL,
  char_len       INTEGER NOT NULL,
  body           BLOB NOT NULL,                -- zstd(规范文本)
  spans          BLOB NOT NULL,                -- zstd(位置表)
  flags          INTEGER NOT NULL DEFAULT 0,   -- 1 截断，2 含待 OCR 页，4 含乱码页，8 含低置信度页
  seq            INTEGER NOT NULL,             -- 最近一次变更的序号，用于对账
  UNIQUE (content_hash, parser)
) STRICT;
CREATE INDEX IF NOT EXISTS texts_seq ON texts(seq);

CREATE TABLE IF NOT EXISTS files (
  id          INTEGER PRIMARY KEY,
  root_id     INTEGER NOT NULL REFERENCES roots(id) ON DELETE CASCADE,
  rel_path    TEXT NOT NULL,                   -- 相对 root
  name        TEXT NOT NULL,                   -- NFC 形式的文件名
  ext         TEXT NOT NULL,                   -- 小写，不含点
  size        INTEGER NOT NULL,
  mtime       INTEGER NOT NULL,
  ctime       INTEGER NOT NULL,
  text_id     INTEGER REFERENCES texts(id),
  status      TEXT NOT NULL CHECK (status IN ('pending','parsing','ok','partial','failed','skipped')),
  reason      TEXT,                            -- 失败原因码
  attempts    INTEGER NOT NULL DEFAULT 0,
  UNIQUE (root_id, rel_path)
) STRICT;
CREATE INDEX IF NOT EXISTS files_text ON files(text_id);
CREATE INDEX IF NOT EXISTS files_todo ON files(status) WHERE status IN ('pending','parsing');

CREATE TABLE IF NOT EXISTS tombstones (text_id INTEGER PRIMARY KEY, seq INTEGER NOT NULL) STRICT;

CREATE TABLE IF NOT EXISTS ocr_pages (
  content_hash BLOB NOT NULL,
  page         INTEGER NOT NULL,
  engine       TEXT NOT NULL,                  -- 'ppocrv6-medium'、'http:<接口名>'
  confidence   REAL,
  result       BLOB NOT NULL,                  -- zstd(JSON：[{text, box, conf}])
  PRIMARY KEY (content_hash, page, engine)
) STRICT;

CREATE TABLE IF NOT EXISTS egress_log (
  id        INTEGER PRIMARY KEY,
  at        INTEGER NOT NULL,
  purpose   TEXT NOT NULL CHECK (purpose IN ('ocr','chat','embedding')),
  endpoint  TEXT NOT NULL,
  mode      TEXT NOT NULL CHECK (mode IN ('auto','manual')),
  files     TEXT NOT NULL,                     -- JSON：[{path, chars, pages}]
  chars     INTEGER NOT NULL,
  ok        INTEGER NOT NULL
) STRICT;
