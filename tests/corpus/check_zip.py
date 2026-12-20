# SPDX-License-Identifier: AGPL-3.0-only
"""传入 rabsou-cli。仅操作临时库和合成 ZIP，报告统计数。"""
import json
import sqlite3
import subprocess
import sys
import tempfile
from io import BytesIO
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo
from zlib import crc32
from struct import pack


def archive(files):
    output = BytesIO()
    with ZipFile(output, 'w') as z:
        for name, value in files.items():
            z.writestr(ZipInfo(name), value)
    return output.getvalue()


def check(cli, base):
    root, data = base / 'files', base / 'data'
    root.mkdir()

    def run(*args):
        proc = subprocess.run([cli, '--data', data, '--json', *args],
                              capture_output=True, check=True, timeout=180)
        return json.loads(proc.stdout)

    def count(word):
        return run('search', word)['total']

    def rows():
        with sqlite3.connect(data / 'main.db') as db:
            return {row[0]: row[1:] for row in db.execute(
                'SELECT rel_path,id,text_id,status,reason,container_id FROM files')}

    def enable(value):
        with sqlite3.connect(data / 'main.db') as db:
            db.execute('UPDATE roots SET archives=?,excludes=?', (value, '["**/忽略/**"]'))

    contents = {'合同/金额.txt': '合同金额甲', '说明.md': '资料正文', '忽略/秘密.txt': '排除测试',
                '../越界.txt': '越界测试', '路径//错误.txt': '越界测试', '未知.zzz': '未知格式正文'}
    main = root / '资料.zip'
    main.write_bytes(archive(contents))
    (root / '说明.md').write_text('资料正文')
    run('root', 'add', root)
    run('index')
    assert len(rows()) == 2 and count('资料.zip') == 1 and count('合同金额') == 0
    enable(1)
    result = run('index')
    first = rows()
    print('首次开启', len(first), result['parsed'], result['failed'], flush=True)
    assert len(first) == 5 and count('合同金额甲') == 1 and count('资料正文') == 2
    assert first['说明.md'][1] == first['资料.zip/说明.md'][1]
    assert count('越界测试') == count('排除测试') == count('未知格式正文') == 0
    assert count('未知.zzz') == 1
    assert run('index')['parsed'] == 0
    contents['合同/金额.txt'] = '合同金额乙'
    main.write_bytes(archive(contents))
    assert run('index')['parsed'] == 1
    assert count('合同金额甲') == 0 and count('合同金额乙') == 1
    assert first['资料.zip/说明.md'] == rows()['资料.zip/说明.md']
    del contents['合同/金额.txt']
    main.write_bytes(archive(contents))
    assert run('index')['parsed'] == 0 and count('合同金额乙') == 0
    print('默认关闭=通过 同内容共用=通过 同大小同时间改写解析=1 删除重解析=0', flush=True)

    for i in range(20):
        (root / f'{i}.zip').write_bytes(archive({f'预算{i}.txt': f'逐包核对预算{i}'}))
    gbk = archive({f'abcd{i:03}.txt': f'国标编码样本{i}' for i in range(200)})
    (root / '国标.zip').write_bytes(gbk.replace(b'abcd', '成员'.encode('gbk')))
    (root / '统一.zip').write_bytes(archive({f'成员{i:03}.txt': f'统一编码样本{i}' for i in range(200)}))
    raw = b'example.txt'
    path = '扩展字段.txt'.encode()
    item = ZipInfo(raw.decode())
    item.extra = pack('<HHBI', 0x7075, 5 + len(path), 1, crc32(raw)) + path
    with ZipFile(root / '扩展.zip', 'w') as z:
        z.writestr(item, '路径扩展验证')
    deep = archive({'四层.txt': '四层隐藏文字'})
    inside = archive({'三层.txt': '三层正文测试', '四.zip': deep})
    (root / '一.zip').write_bytes(archive({'二.zip': archive({'三.zip': inside})}))
    with ZipFile(root / '上限.zip', 'w', ZIP_DEFLATED) as z:
        with z.open('大文件.txt', 'w') as f:
            block = bytes(1 << 20)
            for _ in range(1024):
                f.write(block)
        z.writestr('高压缩比.txt', bytes(65 << 20))
        z.writestr('正常.txt', '上限后正常正文')
    (base / 'secret.txt').write_text('加密测试内容')
    subprocess.run(['zip', '-q', '-P', 'sample', root / '加密.zip', 'secret.txt'],
                   cwd=base, capture_output=True, check=True)
    with ZipFile(root / '加密.zip', 'a') as z:
        z.writestr('公开.txt', '加密包内公开资料')
    run('index')
    current = rows()
    assert count('逐包核对预算') == 20
    for prefix in ['国标', '统一']:
        assert all(f'{prefix}.zip/成员{i:03}.txt' in current for i in range(200))
    assert '扩展.zip/扩展字段.txt' in current
    assert count('三层正文测试') == 1 and count('四层隐藏文字') == 0
    assert current['上限.zip/大文件.txt'][3] == 'limit' and count('上限后正常正文') == 1
    assert current['加密.zip/secret.txt'][3] == 'password' and count('加密包内公开资料') == 1
    assert run('index')['parsed'] == 0
    with sqlite3.connect(data / 'main.db') as db:
        assert db.execute('SELECT count(*) FROM egress_log').fetchone() == (0,)
        assert not db.execute('PRAGMA foreign_key_check').fetchall()
        outer = current['上限.zip'][0]
        limits = json.loads(db.execute("SELECT value FROM meta WHERE key=?", (f'archive:{outer}',)).fetchone()[0])['limits']
        assert limits[str(current['上限.zip/大文件.txt'][0])] == 'limit_member'
        assert limits[str(current['上限.zip/高压缩比.txt'][0])] == 'limit_ratio'
    print('成员大小与压缩比分别提示=2')
    print('合成包=20 UTF-8=200 GBK=200 扩展字段=1 嵌套=3 超限=limit 加密=password 外发=0', flush=True)
    (root / '回退.zip').write_bytes(archive({'X.txt': '回退编码文字'}).replace(b'X.txt', b'\x82.txt'))
    (root / '数量.zip').write_bytes(archive({f'{i}.zzz': b'' for i in range(10001)}))
    run('index')
    current = rows()
    assert '回退.zip/é.txt' in current and count('回退编码文字') == 1
    assert current['数量.zip'][2] == 'partial'
    assert '数量.zip/9999.zzz' in current and '数量.zip/10000.zzz' not in current
    assert sum(key.startswith('数量.zip/') for key in current) == 10000
    print('CP437 回退=通过 数量上限=10000 整包标记=partial', flush=True)
    enable(0)
    run('index')
    assert all(row[-1] is None for row in rows().values())
    assert count('三层正文测试') == 0 and count('资料正文') == 1
    print('关闭后残留成员=0')


if __name__ == '__main__':
    try:
        with tempfile.TemporaryDirectory() as tmp:
            check(Path(sys.argv[1]).resolve(), Path(tmp))
    except Exception as exc:
        import traceback
        line = traceback.extract_tb(exc.__traceback__)[-1].lineno
        sys.exit(f'ZIP 核对失败（{type(exc).__name__}，行 {line}）')
