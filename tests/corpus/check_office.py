# SPDX-License-Identifier: AGPL-3.0-only
"""核对 make_corpus 生成的 50 组 Office 文件。只输出汇总，不回显路径或正文。"""
import json
import re
import subprocess
import sys
import unicodedata
from collections import Counter
from pathlib import Path
from xml.etree import ElementTree
from zipfile import ZipFile

from openpyxl import load_workbook


def canonical(value):
    text = ''.join(
        unicodedata.normalize('NFKC', c)
        if '\u2f00' <= c <= '\u2fd5' or '\ufb00' <= c <= '\ufb06' else c
        for c in value if c not in '\r\n\f\0\xad\u200b\u200c\u200d\u2060\ufeff'
    )
    return unicodedata.normalize('NFC', text)


def paragraphs(archive, name):
    root = ElementTree.fromstring(archive.read(name))
    for para in root.iterfind('.//{*}p'):
        line = ''.join(t.text or '' for t in para.iterfind('.//{*}t'))
        if value := canonical(line):
            yield value


def expected(path):
    # 直接读生成文件，避免将生成器主动省略的原稿内容计入比较。
    if path.suffix == '.xlsx':
        book = load_workbook(path, data_only=True)
        try:
            for sheet, ws in enumerate(book):
                if any(c.value is not None for c in ws[1]):
                    raise ValueError('生成样本必须包含首行空白')
                for row in ws.iter_rows():
                    for c in row:
                        if c.value is not None:
                            yield (sheet, ws.title, c.row - 1, c.column - 1), canonical(str(c.value))
        finally:
            book.close()
        return

    with ZipFile(path) as archive:
        if path.suffix == '.docx':
            for line in paragraphs(archive, 'word/document.xml'):
                yield 'Para', line
            return
        for name in archive.namelist():
            part = re.fullmatch(r'ppt/(slides/slide|notesSlides/notesSlide)(\d+)\.xml', name)
            if part:
                for line in paragraphs(archive, name):
                    yield (int(part[2]) - 1, name.startswith('ppt/notes')), line


def actual(cli, path):
    output = subprocess.run([cli, 'extract', path, '--spans', '--json'],
                            capture_output=True, check=True, timeout=135)
    doc = json.loads(output.stdout)
    if doc['partial']:
        raise ValueError('提取不完整')
    text = doc['text'].encode()
    spans = doc['spans']
    for i, span in enumerate(spans):
        end = spans[i + 1]['start'] if i + 1 < len(spans) else len(text)
        line = text[span['start']:end].decode()
        loc = span['loc']
        if loc == 'Whole' and line == '\n':
            continue
        if 'Cell' in loc:
            c = loc['Cell']
            yield (c['sheet'], doc['sheet_names'][c['sheet']], c['row'], c['col']), line
        elif 'Slide' in loc:
            slide = loc['Slide']
            yield (slide['slide'], slide['notes']), line
        elif 'Para' in loc:
            yield 'Para', line
        else:
            raise ValueError('意外的定位类型')


def check(cli, root):
    success = True
    for ext in ('docx', 'xlsx', 'pptx'):
        missing = errors = chars = blocks = extra = 0
        for i in range(50):
            path = root / f'{i:02}.{ext}'
            want = Counter(expected(path))
            got = Counter(actual(cli, path))
            if not want:
                raise ValueError('样本为空')
            blocks += want.total()
            chars += sum(len(line) * count for (_, line), count in want.items())
            missing += (want - got).total()
            extra += (got - want).total()
            if ext == 'xlsx':
                addresses = Counter(key for key, _ in want.elements())
                found = Counter(key for key, _ in got.elements())
                errors += (addresses - found).total() + (found - addresses).total()
        print(f'{ext} 文件=50 段落或单元格={blocks} 字符={chars} 缺失或不一致={missing} 多出={extra}',
              f'地址错误={errors}' if ext == 'xlsx' else '', flush=True)
        success &= missing == errors == extra == 0
    return 0 if success else 1


if __name__ == '__main__':
    try:
        sys.exit(check(Path(sys.argv[1]).resolve(), Path(sys.argv[2])))
    except Exception as error:
        sys.exit(f'文件核对失败（{type(error).__name__}）')
