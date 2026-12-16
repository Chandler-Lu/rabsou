-- SPDX-License-Identifier: AGPL-3.0-only
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
-- 初始行：schema_version='1'，commit_seq='0'，norm_version='1'
CREATE TABLE texts (                           -- 一份不同的内容一行，重复文件共用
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
CREATE INDEX texts_seq ON texts(seq);
