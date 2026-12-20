# SPDX-License-Identifier: AGPL-3.0-only
"""合成一万个文档，隔离进程的临时目录，前后比较完整清单。"""
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile


def generate(folder):
    for i in range(10_000):
        ext = ("txt", "md", "html", "rtf", "docx")[i % 5]
        path = folder / f"sample{i}.{ext}"
        text = f"adhocTest CacheReuse {i}"
        if ext == "docx":
            with ZipFile(path, "w") as doc:
                doc.writestr("[Content_Types].xml", '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>')
                doc.writestr("_rels/.rels", '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>')
                doc.writestr("word/_rels/document.xml.rels", '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>')
                doc.writestr("word/document.xml", f'<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>')
        else:
            if ext == "html":
                text = f"<html><body><p>{text}</p></body></html>"
            if ext == "rtf":
                text = r"{\rtf1\ansi " + text + "}"
            path.write_text(text, encoding="utf-8")
    (folder / ".hidden.txt").write_text("adhocTest", encoding="utf-8")


with TemporaryDirectory() as base:
    root = Path(base)
    files, data, temp = (root / name for name in ("files", "data", "temp"))
    for directory in (files, data, temp):
        directory.mkdir()
    generate(files)
    before = set(root.rglob("*"))
    env = dict(os.environ, TMPDIR=str(temp), TEMP=str(temp), TMP=str(temp))
    subprocess.run([sys.argv[1], files, data], env=env, check=True)
    assert before == set(root.rglob("*"))
    print("数据目录、临时目录及源目录文件清单未变")
