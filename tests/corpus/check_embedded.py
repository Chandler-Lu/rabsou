# SPDX-License-Identifier: AGPL-3.0-only
"""生成文字图片、DOCX 和 PPTX。使用单独的临时索引库做本地识别对照。"""
import json
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path

from docx import Document
from PIL import Image, ImageDraw, ImageFont
from openpyxl import Workbook
from openpyxl.drawing.image import Image as SheetImage
from pptx import Presentation
from pptx.util import Inches


def generate(base, font_path):
    images, docs = base / 'images', base / 'docs'
    images.mkdir()
    docs.mkdir()
    font = ImageFont.truetype(str(font_path), 42)
    words = []
    topics = ['采购明细', '合同金额', '收货地址', '项目进度', '设备清单']
    for group in range(10):
        doc = Document() if group < 5 else Presentation()
        for n in range(5):
            i = group * 5 + n
            line = f'测试资料{topics[n]}编号{i:03}'
            words.append(line)
            name = images / f'{i:02}.png'
            image = Image.new('RGB', (680 + i, 96), 'white')
            ImageDraw.Draw(image).text((20, 12), line, fill='black', font=font)
            image.save(name)
            if group < 5:
                p = doc.add_paragraph(f'正文定位第{n}段')
                p.add_run().add_picture(str(name))
            else:
                slide = doc.slides.add_slide(doc.slide_layouts[6])
                slide.shapes.add_textbox(0, 0, Inches(5), Inches(1)).text = f'正文定位第{n}页'
                slide.shapes.add_picture(str(name), 0, Inches(1))
        ext = 'docx' if group < 5 else 'pptx'
        doc.save(docs / f'{group}.{ext}')
    return words


def enable_embedded(db):
    with sqlite3.connect(db / 'main.db') as con:
        con.execute("INSERT INTO meta SELECT 'embedded:'||id, 'pending' FROM roots")


def verify(cli, models, font_path, preview, base):
    from compression import zstd
    from difflib import SequenceMatcher
    words = generate(base, font_path)

    def run(db, *args):
        proc = subprocess.run([cli, '--data', db, '--json', *args],
                              check=True, capture_output=True, timeout=600)
        return json.loads(proc.stdout)

    def rows(db):
        with sqlite3.connect(db / 'main.db') as con:
            return {name: zstd.decompress(body).decode() for name, body in con.execute(
                'SELECT name,body FROM files JOIN texts ON files.text_id=texts.id')}

    def score(raw):
        return sum(sum(block.size for block in SequenceMatcher(None, word, line).get_matching_blocks())
                   for word, line in zip(words, raw, strict=True))

    results = []
    for kind in ('images', 'docs'):
        db = base / ('data-' + kind)
        run(db, 'root', 'add', base / kind)
        if kind == 'docs':
            default = run(db, 'index')
            assert not default['needs_model'] and default['ocr_pages'] == 0
            assert len(rows(db)) == 10 and all('正文定位' in text for text in rows(db).values())
            enable_embedded(db)
            pending = run(db, 'index')
            assert pending['needs_model'] and len(rows(db)) == 10
        (db / 'models').mkdir(exist_ok=True)
        (db / 'models/pp-ocrv6').symlink_to(models, target_is_directory=True)
        report = run(db, 'index')
        data = rows(db)
        print(kind, '文件', len(data), '识别', report['ocr_pages'], '复用', report['ocr_reused'], '失败', report['failed'], flush=True)
        assert report['ocr_pages'] == 50 and report['failed'] == 0
        if kind == 'images':
            raw = [text.strip() for _, text in sorted(data.items())]
        else:
            raw = [line for _, text in sorted(data.items()) for line in text.splitlines()
                   if not line.startswith('正文定位')]
            assert len(raw) == 50
        results.append(score(raw))
        assert run(db, 'index')['parsed'] == 0
    assert results[1] >= results[0] > 0
    print(f'独立图片命中字符={results[0]} 内嵌图片命中字符={results[1]} 标准答案字符={sum(map(len, words))}', flush=True)

    import shutil
    db = base / 'data-docs'
    subprocess.run([preview, db], check=True, timeout=120)
    book = Workbook()
    sheet = book.active
    sheet['A1'], sheet['AB7'], sheet['AB8'] = '首行', '插图前', '插图后'
    sheet.add_image(SheetImage(base / 'images/00.png'), 'AB7')
    book.save(base / 'docs/anchor.xlsx')
    report = run(db, 'index')
    assert report['ocr_reused'] == 1 and report['ocr_pages'] == 0
    body = rows(db)['anchor.xlsx']
    assert body.index('插图前') < body.index('测试资料') < body.index('插图后')
    print('Excel 锚点 AB7=正确 跨文档复用=1')
    with sqlite3.connect(db / 'main.db') as con:
        con.execute("UPDATE texts SET parser_version=1 WHERE parser='office'")
        previous = rows(db)
    report = run(db, 'index')
    assert report['parsed'] == 11 and report['ocr_pages'] == 0
    assert rows(db) == previous
    print('Office 版本升级=11 正文变化=0 新识别=0')
    shutil.copyfile(base / 'images/00.png', base / 'docs/same.png')
    report = run(db, 'index')
    assert report['ocr_pages'] == 0 and report['ocr_reused'] == 1
    with sqlite3.connect(db / 'main.db') as con:
        assert con.execute('SELECT count(*) FROM ocr_pages').fetchone() == (50,)
        assert con.execute('SELECT count(*) FROM egress_log').fetchone() == (0,)
        con.execute("DELETE FROM meta WHERE key LIKE 'embedded:%'")
    run(db, 'index')
    assert all('测试资料' not in text for name, text in rows(db).items() if name != 'same.png')
    assert '测试资料' in rows(db)['same.png']
    assert run(db, 'search', '正文定位')['total'] == 10
    assert run(db, 'search', '测试资料')['total'] == 1
    assert run(db, 'index')['parsed'] == 0
    enable_embedded(db)
    report = run(db, 'index')
    assert report['ocr_pages'] == 0 and run(db, 'search', '测试资料')['total'] == 12
    with sqlite3.connect(db / 'main.db') as con:
        con.execute('UPDATE roots SET local_ocr=0')
    run(db, 'index')
    assert all('测试资料' not in text for name, text in rows(db).items() if name != 'same.png')
    print('默认关闭=通过 同图复用=1 关闭后内嵌文字=0 正文命中=10 独立图片命中=1 重新开启命中=12 外发=0')

    # 两个目录共享相同内容时，只有已开启的副本可命中图片文字。
    db = base / 'data-isolation'
    for folder in ('first', 'second'):
        root = base / folder
        root.mkdir()
        shutil.copyfile(base / 'docs/5.pptx', root / 'copy.pptx')
        if folder == 'first':
            deck = Presentation()
            slide = deck.slides.add_slide(deck.slide_layouts[6])
            slide.shapes.add_picture(str(base / 'images/00.png'), 0, Inches(1))
            deck.save(root / 'only.pptx')
        run(db, 'root', 'add', root)
    (db / 'models').mkdir(exist_ok=True)
    (db / 'models/pp-ocrv6').symlink_to(models, target_is_directory=True)
    assert run(db, 'index')['ocr_pages'] == 0
    assert run(db, 'search', '正文定位')['total'] == 2
    with sqlite3.connect(db / 'main.db') as con:
        con.execute("INSERT INTO meta SELECT 'embedded:'||min(id), 'pending' FROM roots")
    assert run(db, 'index')['ocr_pages'] == 6
    hits = run(db, 'search', '测试资料')['hits']
    assert sorted(h['relative'] for h in hits) == ['copy.pptx', 'only.pptx']
    assert len({h['rootId'] for h in hits}) == 1
    assert run(db, 'index')['parsed'] == 0
    print('跨目录同文档图片命中=1 纯图片文档重新索引=1 重扫解析=0')


if __name__ == '__main__':
    try:
        with tempfile.TemporaryDirectory() as tmp:
            verify(*(Path(arg).resolve() for arg in sys.argv[1:]), Path(tmp))
    except Exception as error:
        import traceback
        line = traceback.extract_tb(error.__traceback__)[-1].lineno
        sys.exit(f'内嵌图核对失败（{type(error).__name__}，行 {line}）')
