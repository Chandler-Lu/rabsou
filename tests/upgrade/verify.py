# SPDX-License-Identifier: AGPL-3.0-only
"""用四个原版命令行和同一批公开文档建库，存档并验证新版本升级。"""
import argparse
import json
import shutil
import sqlite3
import subprocess
import tempfile
from pathlib import Path

TAGS = ("v0.4", "v0.5", "v0.6", "v0.7")
QUERIES = [
    "配置", "服务", "容器", "数据", "对象", "节点", "开发", "引用", "属性", "支持",
    "api", "Kubernetes", "Pod", "set", "JavaScript", "HTML", "CSS", "http", "type", "name",
    "配置 服务", "节点 -配置", "示例", "202", "md", "1", "a", "运行", "页面", "文档",
]


def run(binary, *args):
    output = subprocess.run([binary, *args], capture_output=True, check=False)
    if output.returncode:
        raise RuntimeError(f"命令失败，退出码 {output.returncode}")
    return output.stdout


def snapshot(binary, data):
    # 原版进程均已退出，确认没有未合并的 WAL 再读取静态快照。
    wal = data.with_name("main.db-wal")
    assert not wal.exists() or wal.stat().st_size == 0
    with sqlite3.connect(data.as_uri() + "?mode=ro&immutable=1", uri=True) as db:
        files, texts, seq = db.execute(
            "SELECT (SELECT count(*) FROM files), (SELECT count(*) FROM texts),"
            " (SELECT value FROM meta WHERE key='commit_seq')"
        ).fetchone()
        state = db.execute(
            "SELECT id, text_id, status, attempts FROM files ORDER BY id"
        ).fetchall()
    assert files == 96 and texts > 0
    matches = []
    for query in QUERIES:
        result = json.loads(run(binary, "--data", data.parent, "--json", "search",
                                query, "--limit", "200"))
        rows = sorted((r["fileId"], r["count"], r["nameHit"]) for r in result["hits"])
        assert len(rows) == result["total"]
        matches.append(rows)
    assert len(matches) == 30 and sum(bool(m) for m in matches) >= 20
    return (files, texts, seq, state, matches)


def prepare(root, source, binaries):
    corpus = sorted(source.rglob("*.md"))
    assert len(corpus) >= 96
    files = root / "samples"
    files.mkdir()
    for index in range(96):
        shutil.copyfile(corpus[len(corpus) * index // 96], files / f"sample-{index:03}.md")
    for tag in TAGS:
        old = binaries / tag / "rabsou-cli"
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            data = Path(tmp) / "db"
            run(old, "--data", data, "root", "add", files)
            run(old, "--data", data, "index")
            before = snapshot(old, data / "main.db")
            (root / f"{tag}.json").write_text(json.dumps(before))
            shutil.make_archive(str(root / tag), "zip", data)
            print(tag, "原库文件", before[0], "正文", before[1],
                  "非空查询", sum(map(bool, before[-1])), flush=True)


def verify(root, current, recover):
    for tag in TAGS:
        expected = json.loads((root / f"{tag}.json").read_text())
        with tempfile.TemporaryDirectory(dir=root) as tmp:
            data = Path(tmp)
            shutil.unpack_archive(root / f"{tag}.zip", tmp)
            before = snapshot(current, data / "main.db")
            assert json.loads(json.dumps(before)) == expected, tag
            assert run(recover, data).strip() == f"0 {before[1]}".encode(), tag
            assert run(recover, data).strip() == b"0 0", tag
            report = json.loads(run(current, "--data", data, "--json", "index"))
            assert report["parsed"] == 0 and report["indexed"] == 96, tag
            after = snapshot(current, data / "main.db")
            assert after == before, tag
            print(tag, "文件", after[0], "正文", after[1],
                  "查询=30 差异=0 重新解析=0 再次重建=0", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("root", type=Path)
    parser.add_argument("--prepare", type=Path, metavar="公开语料")
    parser.add_argument("--binaries", type=Path)
    parser.add_argument("--current", type=Path)
    parser.add_argument("--recover", type=Path)
    options = parser.parse_args()
    base = options.root.resolve()
    if options.prepare and options.binaries:
        prepare(base, options.prepare, options.binaries)
    if options.current and options.recover:
        verify(base, options.current, options.recover)
