# SPDX-License-Identifier: AGPL-3.0-only
"""用法：python3 check_office_variants.py <CLI> <六种 Office 生成语料目录> <SheetJS xlsx.mjs>。"""
import json
import re
import shutil
import subprocess
import sys
from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory
from xml.etree import ElementTree as ET
from zipfile import ZIP_DEFLATED, ZipFile

import openpyxl

COUNT = 20
MAIN = {'docx': 'word/document.xml', 'xlsx': 'xl/workbook.xml', 'pptx': 'ppt/presentation.xml'}
OOXML = 'application/vnd.openxmlformats-officedocument.'
MS = 'application/vnd.ms-'
TYPES = {
    'docx': {
        'docm': MS + 'word.document.macroEnabled.main+xml',
        'dotx': OOXML + 'wordprocessingml.template.main+xml',
        'dotm': MS + 'word.template.macroEnabledTemplate.main+xml',
    },
    'xlsx': {
        'xlsm': MS + 'excel.sheet.macroEnabled.main+xml',
        'xltx': OOXML + 'spreadsheetml.template.main+xml',
        'xltm': MS + 'excel.template.macroEnabled.main+xml',
    },
    'pptx': {
        'pptm': MS + 'powerpoint.presentation.macroEnabled.main+xml',
        'potx': OOXML + 'presentationml.template.main+xml',
        'potm': MS + 'powerpoint.template.macroEnabled.main+xml',
        'ppsx': OOXML + 'presentationml.slideshow.main+xml',
        'ppsm': MS + 'powerpoint.slideshow.macroEnabled.main+xml',
    },
}
LEGACY = {'wpt': 'doc', 'ett': 'xls', 'dpt': 'ppt'}
MARKER = '宏部件独有标记'
HAN = '㐀-鿿豈-﫿'


class CheckFailure(Exception):
    pass


def require(ok, message):
    if not ok:
        raise CheckFailure(message)


def variant(source, target, content_type):
    main = Path(MAIN[source.suffix[1:]])
    rels = (main.parent / '_rels' / (main.name + '.rels')).as_posix()
    macro = (main.parent / 'vbaProject.bin').as_posix()
    with ZipFile(source) as src, ZipFile(target, 'w', ZIP_DEFLATED) as dst:
        types = ET.fromstring(src.read('[Content_Types].xml'))
        part = next(el for el in types if el.get('PartName') == '/' + main.as_posix())
        part.set('ContentType', content_type)
        relations = ET.fromstring(src.read(rels))
        if target.suffix.lower().endswith('m'):
            # 只写入惰性标记和部件关系，核对标记不会进入正文。
            ET.SubElement(types, types.tag.replace('}Types', '}Override'),
                          PartName='/' + macro, ContentType=MS + 'office.vbaProject')
            ET.SubElement(relations, relations.tag.replace('}Relationships', '}Relationship'),
                          Id='rIdMacroTest', Target='vbaProject.bin',
                          Type='http://schemas.microsoft.com/office/2006/relationships/vbaProject')
            dst.writestr(macro, MARKER.encode())
        dst.writestr('[Content_Types].xml', ET.tostring(types, encoding='utf-8'))
        dst.writestr(rels, ET.tostring(relations, encoding='utf-8'))
        for name in src.namelist():
            if name not in ('[Content_Types].xml', rels, macro):
                dst.writestr(name, src.read(name))


def binary_books(module, originals, variants):
    for i in range(COUNT):
        book = openpyxl.Workbook()
        book.active.title = '测试表'
        book.active[f'B{7+i}'] = f'二进制工作簿样本{i}'
        book.active[f'AB{10+i}'] = 1200 + i
        hidden = book.create_sheet('隐藏表')
        hidden.sheet_state = 'hidden'
        hidden['C4'] = f'另一张工作表{i}'
        book.save(originals / f'{i}.xlsx')
        book.close()
    subprocess.run(['node', Path(__file__).with_name('write_xlsb.mjs'), module,
                    originals, variants, str(COUNT)], check=True, capture_output=True, timeout=135)


def grams(text):
    text = re.sub(rf'(?<=[{HAN}])[^\S\n](?=[{HAN}])', '', text)
    return Counter(line[i:i + 4] for line in re.findall(f'[{HAN}]+', text)
                   for i in range(len(line) - 3))


def check(cli, samples, module, base):
    folder, originals = base / 'variants', base / 'originals'
    folder.mkdir()
    originals.mkdir()
    probes = {}

    def run(*args):
        proc = subprocess.run([cli, '--data', base / 'index', '--json', *args],
                              capture_output=True, timeout=180)
        require(proc.returncode == 0, '命令行处理失败')
        return json.loads(proc.stdout)

    def extract(path):
        doc = run('extract', path, '--spans')
        require(doc['text'].strip() and doc['spans'] and not doc['partial'], '原文为空或截断')
        return doc

    def compare(ext, pairs):
        total = missing = 0
        for i, (before, path) in enumerate(pairs):
            after = extract(path)
            words = grams(before['text'])
            total += sum(words.values())
            missing += sum((words - grams(after['text'])).values())
            if i == 0:
                probes[ext] = next(iter(words))
            require(before['text'] == after['text'] and MARKER not in after['text'], '正文不一致')
            require(before['spans'] == after['spans'] and
                    before['sheet_names'] == after['sheet_names'], '位置表不一致')
            if ext == 'xlsb':
                cells = [s['loc']['Cell'] for s in after['spans'] if 'Cell' in s['loc']]
                require(after['sheet_names'] == ['测试表', '隐藏表'] and cells == [
                    {'sheet': 0, 'row': 6+i, 'col': 1}, {'sheet': 0, 'row': 9+i, 'col': 27},
                    {'sheet': 1, 'row': 3, 'col': 2}], '二进制单元格地址错误')
                require(after['text'].splitlines() == [
                    f'二进制工作簿样本{i}', str(1200+i), f'另一张工作表{i}'], '单元格内容错误')
        require(len(pairs) >= 20 and total and missing == 0, '语料数量或四字片段检查失败')
        print(f'{ext} 文件={len(pairs)} 正文及位置一致={len(pairs)} 缺失四字片段={missing}/{total}', flush=True)

    for source, targets in TYPES.items():
        inputs = [samples / f'{i:02}.{source}' for i in range(COUNT)]
        expected = [extract(path) for path in inputs]
        for ext, content_type in targets.items():
            pairs = []
            for i, path in enumerate(inputs):
                out = folder / f'{i:02}.{ext if i else ext.upper()}'
                variant(path, out, content_type)
                pairs.append((expected[i], out))
            compare(ext, pairs)

    for ext, source in LEGACY.items():
        pairs = []
        for i in range(COUNT):
            path = samples / f'{i:02}.{source}'
            out = folder / f'{i:02}.{ext if i else ext.upper()}'
            shutil.copyfile(path, out)
            pairs.append((extract(path), out))
        compare(ext, pairs)

    binary_books(module, originals, folder)
    pairs = []
    for i in range(COUNT):
        out = folder / f'{i}.xlsb'
        with ZipFile(out) as package:
            require('xl/workbook.bin' in package.namelist() and
                    'xl/workbook.xml' not in package.namelist(), '缺少二进制工作簿')
        pairs.append((extract(originals / f'{i}.xlsx'), out))
    compare('xlsb', pairs)

    run('root', 'add', folder)
    report = run('index')
    require(report['indexed'] == COUNT * 15 and report['failed'] == 0, '索引数量错误')
    require(run('search', MARKER)['total'] == 0, '宏部件进入索引')
    for ext, word in probes.items():
        hits = run('search', word, '--ext', ext)['total']
        require(0 < hits <= COUNT, f'{ext} 类型筛选错误')
    require(run('search', '二进制工作簿样本', '--ext', 'xlsb')['total'] == COUNT, '二进制检索错误')
    require(run('index')['parsed'] == 0, '重扫时重复解析')
    print(f"已索引={report['indexed']} 失败=0 类型筛选={len(probes)} 宏标记命中=0 XLSB 正文命中={COUNT} 重扫解析=0")


if __name__ == '__main__':
    try:
        with TemporaryDirectory() as tmp:
            check(*(Path(arg).resolve() for arg in sys.argv[1:]), Path(tmp))
    except Exception as error:
        reason = str(error) if isinstance(error, CheckFailure) else type(error).__name__
        sys.exit(f'Office 变体核对失败（{reason}）')
