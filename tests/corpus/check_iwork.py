# SPDX-License-Identifier: AGPL-3.0-only
"""用独立的 Python 读取路径核对 Apache Tika 的四个 iWork 样本。只输出统计。"""
from collections import Counter
from io import BytesIO
import json
import re
import sqlite3
import subprocess
import tempfile
import unicodedata
from pathlib import Path
import sys
from zipfile import ZipFile


def varint(stream):
    number = 0
    for n in range(10):
        byte = stream.read(1)[0]
        number |= (byte & 127) << (7 * n)
        if byte < 128:
            return number
    raise ValueError


def snappy(data):
    stream = BytesIO(data)
    out = bytearray()
    while stream.tell() < len(data):
        assert stream.read(1) == b'\0'
        chunk = BytesIO(stream.read(int.from_bytes(stream.read(3), 'little')))
        size = varint(chunk)
        assert size <= 16 << 20
        plain = bytearray()
        while len(plain) < size:
            tag = chunk.read(1)[0]
            code, n = tag & 3, tag >> 2
            if not code:
                if n >= 60:
                    n = int.from_bytes(chunk.read(n-59), 'little')
                assert n < size
                plain += chunk.read(n+1)
            else:
                distance = int.from_bytes(chunk.read(1 << (code-1)), 'little')
                if code == 1:
                    distance += (n >> 3) << 8
                    n = (n & 7) + 3
                for _ in range(n+1):
                    plain.append(plain[-distance])
        assert len(plain) == size
        out += plain
    return out


def fields(data, key):
    stream = BytesIO(data)
    while stream.tell() < len(data):
        tag = varint(stream)
        wire = tag & 7
        if not wire:
            value = varint(stream)
        else:
            size = varint(stream) if wire == 2 else {1: 8, 5: 4}[wire]
            assert size <= len(data) - stream.tell()
            value = stream.read(size)
        if tag >> 3 == key:
            yield value


def messages(data):
    stream = BytesIO(data)
    while stream.tell() < len(data):
        info = stream.read(varint(stream))
        for part in fields(info, 2):
            kind = next(fields(part, 1))
            size = next(fields(part, 3))
            yield kind, stream.read(size)


def reference(path):
    text, cells = [], []
    book = ZipFile(path)
    nested = next((n for n in book.namelist() if n.endswith('Index.zip')), None)
    if nested:
        book = ZipFile(BytesIO(book.read(nested)))
    for part in book.namelist():
        if not part.endswith('.iwa') or 'MasterSlide' in part:
            continue
        for kind, raw in messages(snappy(book.read(part))):
            if kind == 2001:
                for value in fields(raw, 3):
                    word = value.decode()
                    if word:
                        text.append((part,word))
            if kind == 6005:
                for item in fields(raw, 3):
                    cells.extend(v.decode() for v in fields(item, 3) if v)
    return text, cells


def baseline(folder):
    for name in ['testPages2013.pages', 'testNumbers2013.numbers', 'testKeynote2013.key', 'testKeynote2018.key']:
        text, cells = reference(folder / name)
        print(name, '原始段', len(text), '含段间换行字符', len('\n'.join(s for _,s in text)), '去占位后非空段',sum(bool(s.replace('\ufffc','').strip()) for _,s in text), '表格', len(cells), flush=True)


def integer(n):
    out = bytearray()
    while n >= 128:
        out.append((n & 127) | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def block(n, value):
    return integer(n * 8 + 2) + integer(len(value)) + value


def message(kind, value):
    body = block(3, value.encode())
    if kind == 6005:
        body = block(3, body)
    header = block(2, b'\x08' + integer(kind) + b'\x18' + integer(len(body)))
    return integer(len(header)) + header + body


def chunk(payload):
    assert 0 < len(payload) < 256
    literal = bytes([(len(payload)-1)*4]) if len(payload) <= 60 else bytes([240, len(payload)-1])
    compressed = integer(len(payload)) + literal + payload
    return bytes([0]) + len(compressed).to_bytes(3, 'little') + compressed


def fixture(ext, i, nested):
    word = f'预览核对第{i:03}组数据'
    kind = 6005 if ext == 'numbers' else 2001
    raw = message(901, '忽略的属性') + message(kind, word) + message(kind, '分块文字\ufffc核对')
    buf = BytesIO()
    with ZipFile(buf, 'w') as z:
        part = 'Slide-3' if ext == 'key' else 'Document'
        z.writestr(f'Index/{part}.iwa', chunk(raw[:12]) + chunk(raw[12:]))
        z.writestr('Index/MasterSlide-1.iwa', chunk(message(2001, '占位母版')))
    if nested:
        outer = BytesIO()
        with ZipFile(outer, 'w') as z:
            z.writestr('Index.zip', buf.getvalue())
        buf = outer
    return buf.getvalue()


def normalized(s):
    return re.sub(r'[\s\ufffc\xad\u200b-\u200d\ufeff]', '', unicodedata.normalize('NFC', s))


def verify(cli, folder, models):
    def extract(path):
        return json.loads(subprocess.run([cli, 'extract', path, '--spans', '--json'],
                                         capture_output=True, check=True, timeout=120).stdout)

    def compare(path):
        parts, cells = reference(path)
        result = extract(path)
        assert not result['partial']
        got = normalized(result['text'])
        assert '占位母版' not in got and '\ufffc' not in result['text']
        expected, actual = Counter(), Counter(got[i:i+4] for i in range(len(got)-3))
        for cell in cells:
            assert normalized(cell) in got
        for name, value in parts:
            if 'Slide-' in name:
                slide = int(name.split('Slide-')[-1].split('.')[0])
                if not any(n.endswith('/Slide.iwa') for n,_ in parts):
                    slide -= 1
                raw = result['text'].encode()
                spans = result['spans']
                collected = ''
                for j, span in enumerate(spans):
                    loc = span['loc']
                    if 'Slide' in loc and loc['Slide']['slide'] == slide:
                        end = spans[j+1]['start'] if j+1 < len(spans) else len(raw)
                        collected += raw[span['start']:end].decode()
                assert normalized(value) in normalized(collected)
        for value in [s for _,s in parts]+cells:
            plain = normalized(value)
            expected.update(plain[i:i+4] for i in range(len(plain)-3))
        return sum((expected-actual).values()), sum(expected.values())

    for path in sorted(folder.glob('*20*')):
        missing, grams = compare(path)
        print(path.name, f'四字片段缺失={missing}/{grams}', flush=True)
        assert missing*100 < grams
    assert len(extract(folder / 'testPages.pages')['text']) > 1900
    locked = subprocess.run([cli, 'extract', folder / 'testPagesPwdProtected.pages', '--json'], capture_output=True)
    assert locked.returncode and b'password' in locked.stderr
    print('旧版 QuickLook PDF=通过 加密=password', flush=True)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)/'docs'
        root.mkdir()
        db = Path(tmp)/'db'

        def run(*args):
            return json.loads(subprocess.run([cli, '--data', db, '--json', *args],
                                             capture_output=True, check=True, timeout=240).stdout)

        for ext in ['pages', 'numbers', 'key']:
            gaps = total = 0
            for i in range(20):
                doc = root/f'{i}.{ext}'
                doc.write_bytes(fixture(ext, i, i % 2))
                lost, count = compare(doc)
                gaps += lost
                total += count
            print(ext, f'合成文件=20 其中内层包=10 四字片段缺失={gaps}/{total}', flush=True)
            assert gaps == 0 and total
        run('root', 'add', root)
        assert run('index')['indexed'] == 60 and run('index')['parsed'] == 0
        if sys.platform == 'darwin':
            package = root/'包目录.pages'
            package.mkdir()
            part = package/'Index.zip'
            part.write_bytes(fixture('pages', 200, False))
            (package/'旁路.txt').symlink_to(root/'1.pages')
            assert run('index')['indexed'] == 61
            assert run('search', '第200组数据')['total'] == 1
            part.write_bytes(fixture('pages', 201, False))
            assert run('index')['parsed'] == 1 and run('search', '第201组数据')['total'] == 1
            with sqlite3.connect(db/'main.db') as con:
                assert con.execute("SELECT size FROM files WHERE name='包目录.pages'").fetchone()[0] == part.stat().st_size
            print('包目录计数=1 部件改写重解析=1 链接跳过=通过', flush=True)
        (db/'models').mkdir(exist_ok=True)
        (db/'models/pp-ocrv6').symlink_to(models, target_is_directory=True)
        for filename in ['testKeynote.key', 'testNumbers.numbers']:
            (root/filename).write_bytes((folder/filename).read_bytes())
        report = run('index')
        print('旧版缩略图本地识别', report['ocr_pages'], '失败',report['failed'], flush=True)
        assert report['ocr_pages'] == 2 and run('index')['parsed'] == 0
        with sqlite3.connect(db/'main.db') as con:
            assert con.execute('SELECT count(*) FROM egress_log').fetchone()[0] == 0
        print('外发=0')


if __name__ == '__main__':
    try:
        if len(sys.argv) == 2:
            baseline(Path(sys.argv[1]))
        else:
            verify(*(Path(p).resolve() for p in sys.argv[1:]))
    except Exception as error:
        import traceback
        line = traceback.extract_tb(error.__traceback__)[-1].lineno
        sys.exit(f'iWork 核对失败（{type(error).__name__}，行 {line}）')
