# SPDX-License-Identifier: AGPL-3.0-only
"""临时生成有批注、备注、隐藏表和公式的文档，核对位置，不保留样本。"""
import json
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

import docx
import openpyxl
import pptx
import xlsxwriter
from pptx.util import Inches


def extract(cli, path):
    out = subprocess.run([cli, 'extract', path, '--spans'], check=True, capture_output=True, timeout=135)
    doc = json.loads(out.stdout)
    body = doc['text'].encode()
    spans = doc['spans']
    assert not doc['partial'] and spans[0]['start'] == 0
    result = {}
    for span, end in zip(spans, spans[1:] + [{'start': len(body)}]):
        block = body[span['start']:end['start']].decode().strip('\n')
        if block:
            if block == '重复文字':
                result.setdefault(block, []).append(span['loc']['Slide']['shape'])
            else:
                assert block not in result
                result[block] = span['loc']
    return result, doc['sheet_names']


def check(cli, root):
    path = root / 'word.docx'
    word = docx.Document()
    word.add_heading('一级标题', 1)
    run = word.add_paragraph().add_run('段落正文')
    word.add_comment(run, text='段落批注', author='测试')
    word.add_table(rows=1, cols=1).cell(0, 0).text = '嵌套表格'
    word.sections[0].header.paragraphs[0].text = '页眉文字'
    word.save(path)
    locations, _ = extract(cli, path)
    assert locations['一级标题']['Para']['heading'] == 1
    assert all('Para' in locations[key] for key in ['段落正文', '段落批注', '嵌套表格', '页眉文字'])
    print('docx 标题、正文、批注、表格、页眉通过')

    path = root / 'slides.pptx'
    deck = pptx.Presentation()
    slide = deck.slides.add_slide(deck.slide_layouts[1])
    slide.shapes.title.text = '标题'
    slide.placeholders[1].text = '第一段\n第二段'
    slide.shapes.add_textbox(Inches(1), Inches(4), Inches(3), Inches(1)).text = '浮动文字'
    slide.notes_slide.notes_text_frame.text = '演讲备注'
    table = slide.shapes.add_table(1, 1, Inches(1), Inches(5), Inches(3), Inches(1))
    table.table.cell(0, 0).text = '幻灯片表格'
    # 创建顺序与版面顺序相反，两个框里放同样的文字。
    for top in (3, 2):
        slide.shapes.add_textbox(Inches(2), Inches(top), Inches(3), Inches(1)).text = '重复文字'
    deck.save(path)
    locations, _ = extract(cli, path)
    for i, text in enumerate(['标题', '第一段', '第二段', '浮动文字']):
        assert locations[text]['Slide'] == {'slide': 0, 'shape': [0, 1, 1, 2][i], 'notes': False}
    assert locations['演讲备注']['Slide']['notes']
    assert locations['幻灯片表格']['Slide']['shape'] == 3
    assert locations['重复文字'] == [5, 4]
    print('pptx 标题、多段文本框、表格、重复文字形状编号、备注通过')

    path = root / 'sheets.xlsx'
    with xlsxwriter.Workbook(path) as book:
        sheet = book.add_worksheet('可见')
        sheet.write('B7', '共享字符串')
        sheet.write_comment('B7', '单元格批注')
        sheet.write_formula('D19', '=20+22', None, 42)
        sheet.insert_textbox('H2', '表内文本框')
        hidden = book.add_worksheet('隐藏')
        hidden.hide()
        hidden.write('AA100', '隐藏文字')
    locations, names = extract(cli, path)
    assert names == ['可见', '隐藏']
    for value, idx, row, col in [('共享字符串', 0, 6, 1), ('单元格批注', 0, 6, 1),
                                 ('42', 0, 18, 3), ('隐藏文字', 1, 99, 26)]:
        assert locations[value]['Cell'] == {'sheet': idx, 'row': row, 'col': col}
    assert '表内文本框' in locations and len(locations) == 5
    book = openpyxl.Workbook()
    book.active['C9'] = '=20+22'
    book.active['F20'] = '正文'
    book.save(path)
    locations, _ = extract(cli, path)
    assert list(locations) == ['正文']
    print('xlsx 隐藏表、跨列地址、批注、文本框、公式有无缓存通过')


if __name__ == '__main__':
    try:
        with TemporaryDirectory() as tmp:
            check(Path(sys.argv[1]).resolve(), Path(tmp))
    except Exception as error:
        sys.exit(f'特殊样本核对失败（{type(error).__name__}）')
