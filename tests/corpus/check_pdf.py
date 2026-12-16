# SPDX-License-Identifier: AGPL-3.0-only
"""比对公开合成语料。依次传入 pdf_corpus 程序、PDFium 动态库和生成的语料目录。"""
import json
import subprocess
import sys
import unicodedata
from pathlib import Path

import pypdfium2
import pypdfium2.raw as raw

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "reference/pdf_reflow"))
from evaluate import grams


def check_spans(path, extracted):
    """对每一个有 PDF 来源的字符，独立按页码和 PDFium 序号回读。"""
    source = []
    with pypdfium2.PdfDocument(path) as doc:
        for page in doc:
            text = page.get_textpage()
            source.append([raw.FPDFText_GetUnicode(text.raw, i)
                           for i in range(raw.FPDFText_CountChars(text.raw))])
            text.close()
            page.close()
    assert len(source) == len(extracted["pages"])
    data = extracted["document"]
    body = data["text"].encode("utf-8")
    spans = data["spans"]
    assert spans and spans[0]["start"] == 0 and not data["partial"]
    verified = 0
    for span, end in zip(spans, spans[1:] + [{"start": len(body)}]):
        assert span["start"] < end["start"] <= len(body)
        run = body[span["start"]:end["start"]].decode("utf-8")
        if span["loc"] == "Whole":
            assert run.isspace()
            continue
        loc = span["loc"]["Pdf"]
        chars = source[loc["page"]]
        for i, c in enumerate(run, loc["char_start"]):
            value = chr(chars[i])
            if value in ("\ufffe", "\x02"):
                value = "-"
            elif value.isspace():
                value = " "
            elif 0x2F00 <= ord(value) <= 0x2FD5 or 0xFB00 <= ord(value) <= 0xFB06:
                value = unicodedata.normalize("NFKC", value)
            else:
                value = unicodedata.normalize("NFC", value)
            if c not in value:
                raise ValueError(f"页 {loc['page']} 字符 {i} 定位错误")
            verified += 1
    assert verified > 0
    return verified


def check_layout(root, prefix, stream):
    missed = total = extra = found = verified = pages = 0
    for i in range(30):
        extracted = json.loads(stream.readline())
        verified += check_spans(root / "pdf" / f"{prefix}_{i:02}.pdf", extracted)
        pages += len(extracted["pages"])
        expected = grams((root / "src" / f"{i:02}.txt").read_text(encoding="utf-8"))
        actual = grams(extracted["document"]["text"])
        unique = [s for s, count in expected.items() if count == 1]
        missed += sum(s not in actual for s in unique)
        total += len(unique)
        extra += sum(count for s, count in actual.items() if s not in expected)
        found += sum(actual.values())
    print(f"{prefix} 文件 30 页 {pages} 回查 {verified} "
          f"漏检 {missed}/{total} = {missed/total:.3%} "
          f"误接 {extra}/{found} = {extra/found:.3%}", flush=True)
    return missed / total <= 0.005 and extra / found <= 0.003


def main():
    exe, library, root = map(Path, sys.argv[1:])
    with subprocess.Popen([exe, library, root], stdout=subprocess.PIPE) as proc:
        passed = [check_layout(root, prefix, proc.stdout)
                  for prefix in ["office", "gov", "chrome", "twocol"]]
        if proc.wait() or not all(passed):
            raise SystemExit(1)


if __name__ == "__main__":
    main()
