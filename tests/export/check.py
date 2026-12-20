# SPDX-License-Identifier: AGPL-3.0-only
"""独立解析 CSV 和 XLSX，不依赖表格软件。"""
import csv
from pathlib import Path
import sys
from xml.etree import ElementTree as ET
from zipfile import ZipFile


def check(row, number, csv_mode):
    name = f'=合成{100001-number},"样本".txt'
    assert len(row) == 12 and int(row[0]) == number
    assert row[1] == ("'" if csv_mode else "") + name
    assert row[3] == row[1] and float(row[7]) == 7.125
    assert "预算" in row[11] and len(row[11]) <= 240 and "  " not in row[11]


folder = Path(sys.argv[1])
with (folder / 'test.csv').open(encoding='utf-8-sig', newline='') as source:
    rows = csv.reader(source)
    assert len(next(rows)) == 12
    for i, row in enumerate(rows, 1):
        check(row, i, True)
    assert i == 100000
with ZipFile(folder / 'test.xlsx') as archive:
    assert '检索条件' in archive.read('xl/workbook.xml').decode()
    with archive.open('xl/worksheets/sheet1.xml') as source:
        frozen = filtered = False
        count = 0
        for _, node in ET.iterparse(source):
            tag = node.tag.split('}')[-1]
            assert tag != 'f'
            if tag == 'pane':
                frozen = node.get('state') == 'frozen'
            if tag == 'autoFilter':
                filtered = node.get('ref') == 'A1:L100001'
            if tag == 'row':
                if count:
                    check([''.join(c.itertext()) for c in node], count, False)
                node.clear()
                count += 1
        assert frozen and filtered and count == 100001
print('CSV、XLSX 各 100000 行，顺序、公式前缀、摘录、冻结和筛选通过')
