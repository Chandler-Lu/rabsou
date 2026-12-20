# SPDX-License-Identifier: AGPL-3.0-only
"""传入 CLI、古登堡同编号 .epub/.mobi/.azw3 目录、Tika 公开样本目录、7zz。只输出汇总数字。"""
from collections import Counter
import json
from pathlib import Path
import re
import sqlite3
import struct
import subprocess
import sys
import tempfile
import unicodedata
from zipfile import ZipFile


def extract(cli, path, error=None):
    result = subprocess.run([cli, 'extract', path, '--json'], capture_output=True, timeout=180)
    if error:
        assert result.returncode and error.encode() in result.stderr
        return
    assert not result.returncode
    return json.loads(result.stdout)['text']


def grams(text):
    text = ''.join(c for c in unicodedata.normalize('NFKC', text).casefold() if c.isalnum())
    return Counter(text[i:i+4] for i in range(len(text)-3))


def compare(want, got):
    a = grams(want)
    assert a
    b = grams(got)
    return (a-b).total(), a.total()


def verify(results, label, minimum):
    missing, count = map(sum, zip(*results))
    print(label, '样本', len(results), '四字片段缺失', missing, '/', count,
          '最大单份缺失率', f'{max(m/n for m,n in results):.4%}', flush=True)
    assert len(results) >= minimum and all(m*100 < n for m,n in results)


def books(cli, folder):
    pairs = [p for p in folder.glob('*.epub') if all(p.with_suffix(x).exists() for x in ('.mobi','.azw3'))]
    results = {x: [] for x in ('.mobi', '.azw3', '.azw')}
    for p in sorted(pairs):
        original = extract(cli, p)
        with tempfile.TemporaryDirectory() as tmp:
            alias = Path(tmp)/'book.azw'
            alias.symlink_to(p.with_suffix('.mobi').resolve())
            for suffix in results:
                src = alias if suffix == '.azw' else p.with_suffix(suffix)
                results[suffix].append(compare(original, extract(cli, src)))
    for suffix, counts in results.items():
        verify(counts, suffix, 20)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)/'samples'
        root.mkdir()
        for suffix in results:
            src = pairs[0].with_suffix('.mobi' if suffix == '.azw' else suffix)
            (root/('sample'+suffix)).write_bytes(src.read_bytes())
        db = Path(tmp)/'db'
        for args in [('root', 'add', root), ('index',)]:
            report = json.loads(subprocess.run([cli,'--data',db,'--json',*args], check=True,
                                               capture_output=True, timeout=180).stdout)
        assert report['indexed'] == 3
        with sqlite3.connect(db/'main.db') as con:
            assert con.execute('select count(*) from egress_log').fetchone()[0] == 0
        print('电子书入库=3 外发=0')


def chm_reference(path, seven):
    from lxml import html
    with path.open('rb') as file:
        lang = int.from_bytes(file.read(24)[20:], 'little')
    result = subprocess.run([seven, 'x', '-so', path, '-ir!*.htm', '-ir!*.html', '-ir!*.xhtml'],
                            check=True, capture_output=True, timeout=120)
    parts = []
    for data in re.split(br'(?i)</html\s*>', result.stdout):
        if not data.strip(b'\x00\r\n\t '):
            continue
        try:
            source = data.decode('utf-8-sig')
        except UnicodeDecodeError:
            source = data.decode({1041: 'cp932', 2052: 'gbk'}.get(lang, 'cp1252'), 'replace')
        page = html.document_fromstring(source)
        for child in page.xpath('//script|//style|//noscript|//template|//iframe'):
            child.drop_tree()
        if page.body is not None:
            parts.append(page.body.text_content())
    return '\n'.join(parts)


def public(cli, folder, seven):
    assert extract(cli,folder/'testJupyter.ipynb')
    for name in ['', '_stored', '_hybrid', '_kf8']:
        assert extract(cli,folder/('testMOBI'+name+('.azw3' if name == '_kf8' else '.mobi')))
    for name in ['_huffcdic', '_huffcdic_broken', '_unknown_compression', '_encrypted']:
        extract(cli,folder/('testMOBI'+name+'.mobi'), 'password' if name == '_encrypted' else 'unsupported')
    extract(cli,folder/'testChm_oom.chm','corrupt')
    print('公开 Notebook=1 电子书=4 加密拦截=1 不支持压缩=3 损坏 CHM=1',flush=True)
    results = []
    for p in sorted(folder.glob('*')):
        if p.suffix.lower() == '.chm' and 'oom' not in p.name:
            results.append(compare(chm_reference(p, seven), extract(cli,p)))
    verify(results, '公开 CHM', 12)


def chm(title, body, codec, lang):
    def number(n):
        data = bytes([n & 127])
        while n >= 128:
            n >>= 7
            data = bytes([128 | (n & 127)]) + data
        return data
    data = bytearray()
    rows = bytearray()
    for name, value in [(b'/1.htm', title), (b'/2.HTML', body)]:
        page = f'<p>{value}</p><script>隐藏文字</script>'.encode(codec)
        rows += number(len(name)) + name + b'\0' + number(len(data)) + number(len(page))
        data += page
    block = bytearray(4096)
    struct.pack_into('<4s4I', block, 0, b'PMGL', 4096-20-len(rows), 0, 0xffffffff, 0xffffffff)
    block[20:20+len(rows)] = rows
    struct.pack_into('<H', block, 4094, 2)
    header = bytearray(120)
    struct.pack_into('<4s5I', header, 0, b'ITSF', 3, 96, 1, 0, lang)
    struct.pack_into('<5Q', header, 56, 96, 24, 120, 4180, 4300)
    directory = bytearray(84)
    struct.pack_into('<4s11I', directory, 0, b'ITSP', 1, 84, 10, 4096, 2, 1, 0xffffffff, 0, 0, 0xffffffff, 1)
    return header + directory + block + data


def synthetic(cli):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)/'samples'
        root.mkdir()
        results = {k: [] for k in ['Notebook', 'XMind Zen', 'XMind 8', 'CHM']}
        for i in range(20):
            title, note, label, body = f'合成测试资料第{i}页', '实验步骤与记录', '复核结果', f'样品编号{i}反应完成'
            path = root/f'{i}.ipynb'
            cells = [{'source': title, 'outputs': [{'output_type': 'stream', 'text': [note]},
                    {'data': {'text/plain': label,'image/png':'隐藏文字'}}]}, {'source':[body]}]
            path.write_text(json.dumps({'cells':cells}), encoding='utf8')
            want = title+note+label+body
            results['Notebook'].append(compare(want,extract(cli,path)))
            for kind, name, value in [
                ('XMind Zen', 'content.json', json.dumps([{'rootTopic': {'title': title,
                  'notes': {'plain': {'content': note}}, 'labels': [label],
                  'children': {'attached': [{'title': body}]}}}])),
                ('XMind 8', 'content.xml', f'<xmap-content><sheet><topic><title>{title}</title>'
                 f'<notes><plain>{note}</plain></notes><labels><label>{label}</label></labels>'
                 f'<children><topics><topic><title>{body}</title></topic></topics></children>'
                 '</topic></sheet></xmap-content>')]:
                path = root/f'{kind}{i}.xmind'
                with ZipFile(path, 'w') as book:
                    book.writestr(name,value)
                results[kind].append(compare(want,extract(cli,path)))
            path = root/f'{i}.chm'
            path.write_bytes(chm(title, body, 'gbk' if i%2 else 'utf8', 2052))
            results['CHM'].append(compare(title+body,extract(cli,path)))
        for kind, items in results.items():
            verify(items, kind, 20)
        db = Path(tmp)/'db'
        def run(*args):
            return json.loads(subprocess.run([cli,'--data',db,'--json',*args], check=True,
                                             capture_output=True, timeout=120).stdout)
        run('root','add',root)
        assert run('index')['indexed'] == 80
        assert run('search','合成测试资料')['total'] == 80
        assert not run('search','隐藏文字')['total']
        assert not run('index')['parsed']
        with sqlite3.connect(db/'main.db') as con:
            assert con.execute('select count(*) from egress_log').fetchone()[0] == 0
        print('合成索引命中=80 脚本和图片内容误入=0 重扫解析=0 外发=0')


if __name__ == '__main__':
    try:
        cli, *extra = [Path(x).resolve() for x in sys.argv[1:]]
        synthetic(cli)
        if extra:
            books(cli, extra[0])
            public(cli, *extra[1:])
    except Exception as error:
        import traceback
        line = traceback.extract_tb(error.__traceback__)[-1].lineno
        sys.exit(f'电子书与笔记核对失败（{type(error).__name__}，行 {line}）')
