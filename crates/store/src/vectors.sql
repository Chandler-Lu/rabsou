-- SPDX-License-Identifier: AGPL-3.0-only
CREATE TABLE IF NOT EXISTS chunks (
  id INTEGER PRIMARY KEY, text_id INTEGER NOT NULL, ord INTEGER NOT NULL,
  start INTEGER NOT NULL, "end" INTEGER NOT NULL,   -- 规范文本的字节区间
  heading TEXT NOT NULL DEFAULT '', UNIQUE (text_id, ord)
) STRICT;
CREATE TABLE IF NOT EXISTS vectors (
  chunk_id INTEGER NOT NULL REFERENCES chunks(id) ON DELETE CASCADE,
  model TEXT NOT NULL, v BLOB NOT NULL,             -- 归一化后乘 127 的 int8
  PRIMARY KEY (chunk_id, model)
) STRICT;
