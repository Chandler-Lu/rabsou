# SPDX-License-Identifier: AGPL-3.0-only
"""用临时合成文档验证本机标注与失败输出。参数为评测程序和公开资料目录。"""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZipFile


def word(path, content):
    with ZipFile(path, "w") as doc:
        doc.writestr("[Content_Types].xml", """
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>""")
        doc.writestr("_rels/.rels", """
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>""")
        doc.writestr("word/document.xml", f"""
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>{content}</w:t></w:r></w:p></w:body>
</w:document>""")


def check(exe, public, tmp):
    count = 0

    def run(*args, error=0):
        nonlocal count
        result = subprocess.run([exe, *args], capture_output=True, timeout=90)
        assert result.returncode == int(bool(error)) and not result.stderr
        stats = json.loads(result.stdout)
        assert stats.get("error", 0) == error
        assert all(type(value) is int for value in stats.values())
        if error:
            assert set(stats) == {"row", "error"}
        count += 1
        return stats

    root = tmp / "docs"
    root.mkdir()
    name = "合成.docx"
    word(root / name, "甲甲甲。工期为三十天。")
    word(tmp / name, "甲甲甲。工期为三十天。")
    draft = tmp / "draft.rabsou-private.json"
    labels = tmp / "labels.rabsou-private.json"
    partial = tmp / "partial.rabsou-private.json"
    rows = [dict(question=f"第{i}个合成项目的工期？", keywords="工期", lang="zh",
                 file=name, excerpt="工期为三十天。") for i in range(50)]

    def annotate(data, path, error=0):
        draft.write_text(json.dumps(data), encoding="utf-8")
        return run("annotate", root, draft, path, error=error)

    for changes, code in [({"file": "../" + name}, 7), ({"file": str(tmp / name)}, 7),
                          ({"excerpt": "乙"}, 8), ({"excerpt": "甲甲"}, 9),
                          ({"excerpt": "甲甲", "occurrence": 3}, 8)]:
        assert annotate([{**rows[0], **changes}], labels, code)["row"] == 1
        assert not labels.exists()
    annotate([rows[0], rows[0]], labels, 3)
    annotate(rows + [rows[0]], labels, 6)
    rows[0].update(excerpt="甲甲", occurrence=2)
    assert annotate(rows[:1], partial)["remaining"] == 49
    run("check", public, "--private", root, partial, error=11)
    assert annotate(rows, labels)["remaining"] == 0
    original = labels.read_bytes()
    assert "工期为三十天" not in original.decode()
    gold = json.loads(original)["cases"][0]["gold"]
    assert (gold["start"], gold["end"]) == (3, 9)
    annotate(rows, labels, 10)
    assert labels.read_bytes() == original
    assert run("check", public, "--private", root, labels)["questions"] == 200
    word(root / name, "乙乙乙。工期为五十天。")
    run("check", public, "--private", root, labels, error=11)
    run("check", tmp, error=2)
    run("grade", public, draft, error=13)
    run("bge", public, tmp, error=5)
    return count


if __name__ == "__main__":
    try:
        if not __debug__:
            raise ValueError
        with tempfile.TemporaryDirectory() as folder:
            print(json.dumps({"passed": check(*sys.argv[1:], Path(folder))}))
    except Exception as exc:
        frame = exc.__traceback__
        while frame.tb_next and frame.tb_next.tb_frame.f_code.co_filename == __file__:
            frame = frame.tb_next
        print(json.dumps({"error": 1, "line": frame.tb_lineno}))
        sys.exit(1)
