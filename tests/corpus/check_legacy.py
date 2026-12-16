# SPDX-License-Identifier: AGPL-3.0-only
"""对照同一份生成文件的 OOXML 原文与旧版 Office 提取结果，只输出汇总。"""
import collections
import json
import re
import subprocess
import sys
from pathlib import Path
from xml.etree.ElementTree import fromstring
from zipfile import ZipFile

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'reference' / 'pdf_reflow'))
from evaluate import grams
from check_office import canonical


def source(path, ext):
    parts = {'doc': 'word/document.xml', 'xls': r'xl/worksheets/sheet\d+\.xml',
             'ppt': r'ppt/(slides/slide|notesSlides/notesSlide)\d+\.xml'}
    with ZipFile(path) as archive:
        names = [n for n in archive.namelist() if re.fullmatch(parts[ext], n)]
        assert names
        for name in names:
            for block in fromstring(archive.read(name)).iterfind('.//{*}' + ('c' if ext == 'xls' else 'p')):
                yield canonical(''.join(node.text or '' for node in block.iterfind('.//{*}t')))


def check(cli, folder, ext):
    docs = sorted(folder.glob('*.' + ext))
    assert len(docs) == 30
    total = missing = chars = lost = 0
    for path in docs:
        original = '\n'.join(source(path.with_suffix('.' + ext + 'x'), ext))
        result = subprocess.run([cli, '--json', 'extract', path, '--spans'], capture_output=True, timeout=135)
        assert result.returncode == 0
        data = json.loads(result.stdout)
        assert not data['partial'] and data['spans'] and all(row['loc'] == 'Whole' for row in data['spans'])
        words = grams(original)
        assert words
        total += len(words)
        missing += len(words.keys() - grams(data['text']).keys())
        before = collections.Counter(c for c in original if not c.isspace())
        chars += before.total()
        lost += (before - collections.Counter(data['text'])).total()
    print(f'{ext} 文件={len(docs)} 缺失四字片段={missing}/{total} 缺失非空白字符={lost}/{chars}')
    return not missing and not lost


if __name__ == '__main__':
    results = [check(sys.argv[1], Path(sys.argv[2]), ext) for ext in ('doc', 'xls', 'ppt')]
    sys.exit(not all(results))
