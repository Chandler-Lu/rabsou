# SPDX-License-Identifier: AGPL-3.0-only
"""传入 rabsou-cli 和 7zz，生成独立测试包和临时库。仅打印汇总。"""
import json
import sqlite3
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from zipfile import ZipFile


def check(cli, seven, base):
    root, data = base / 'files', base / 'db'
    root.mkdir()

    def run(*args):
        proc = subprocess.run([cli, '--data', data, '--json', *args],
                              capture_output=True, check=True, timeout=180)
        return json.loads(proc.stdout)

    def pack(path, inputs, *options):
        tmp = base / 'new.7z'
        subprocess.run([seven, 'a', '-t7z', '-mmt=1', '-mx=1', *options, tmp, *inputs],
                       cwd=base, capture_output=True, check=True, timeout=120)
        tmp.replace(path)

    def rows():
        with sqlite3.connect(data / 'main.db') as con:
            return {path: (text, status, reason) for path, text, status, reason in con.execute(
                'SELECT rel_path,text_id,status,reason FROM files')}

    def count(q):
        return run('search', q)['total']

    members = [f'合同项目{i:03}.txt' for i in range(200)]
    outer = root / '固实.7z'
    for i, name in enumerate(members):
        (base / name).write_text(f'归档检索材料甲{i:03}')
    pack(outer, members, '-ms=on')
    stats = subprocess.run([seven, 'l', '-slt', outer], capture_output=True, check=True).stdout
    assert b'Solid = +' in stats and b'Blocks = 1' in stats
    run('root', 'add', root)
    run('index')
    assert len(rows()) == 1 and count('归档检索') == 0
    with sqlite3.connect(data / 'main.db') as con:
        con.execute('UPDATE roots SET archives=1')
    start = time.monotonic()
    assert run('index')['parsed'] == 200
    elapsed = time.monotonic() - start
    first = rows()
    assert all(first[f'固实.7z/{n}'][0] for n in members)
    assert count('归档检索材料') == 200
    assert run('index')['parsed'] == 0
    print(f'固实块=1 中文文件名=200 正文命中=200 首次索引={elapsed:.3f}s 重扫解析=0', flush=True)
    (base / members[174]).write_text('归档检索材料乙174')
    pack(outer, members, '-ms=on')
    report = run('index')
    assert report['parsed'] == 1 and count('材料乙174') == 1 and count('材料甲174') == 0
    assert rows()['固实.7z/' + members[-1]] == first['固实.7z/' + members[-1]]
    print('同大小改写解析=1 其余复用=199', flush=True)
    for i in range(20):
        (base / '测试.txt').write_text(f'独立文档测试编号{i:03}')
        pack(root / f'{i}.7z', ['测试.txt'], '-ms=off')
    from compression import zstd
    for method in ['Copy', 'LZMA', 'PPMd', 'Deflate']:
        pack(root / f'{method}.7z', ['测试.txt'], '-m0=' + method)
    pack(root / '密文.7z', ['测试.txt'], '-pfixture')
    pack(root / '加密头.7z', ['测试.txt'], '-pfixture', '-mhe=on')
    with (base / '超限.txt').open('wb') as f:
        f.truncate(65 << 20)
    (base / '正常.txt').write_text('独立块保留正常资料')
    pack(root / '独立块.7z', ['超限.txt', '正常.txt'], '-ms=off')
    with ZipFile(base / '三.zip', 'w') as z:
        z.writestr('正文.txt', '混合嵌套第三层')
    pack(base / '二.7z', ['三.zip', '正常.txt'])
    with ZipFile(root / '一.zip', 'w') as z:
        z.write(base / '二.7z', '二.7z')
    pack(root / '混合.7z', ['二.7z','三.zip','正常.txt'])
    run('index')
    files = rows()
    print('文件头加密', files['加密头.7z'][2], '正文加密',files.get('密文.7z/测试.txt', [None]*3)[2],flush=True)
    assert files['加密头.7z'][2] == files['密文.7z/测试.txt'][2] == 'password'
    assert files['独立块.7z/超限.txt'][2] == 'limit'
    assert files['独立块.7z/正常.txt'][0]
    assert count('混合嵌套第三层') == 3 and count('独立文档测试编号') == 24
    assert run('index')['parsed'] == 0
    with sqlite3.connect(data / 'main.db') as con:
        indexed = {path: zstd.decompress(body).decode() for path, body in con.execute(
            'SELECT rel_path,body FROM files JOIN texts ON files.text_id=texts.id')}
        for i in range(20):
            assert indexed[f'{i}.7z/测试.txt'].strip() == f'独立文档测试编号{i:03}'
        for method in ['Copy', 'LZMA', 'PPMd', 'Deflate']:
            assert indexed[f'{method}.7z/测试.txt'].strip() == '独立文档测试编号019'
        print('逐字比对=20 缺失四字片段=0 Copy/LZMA/PPMd/Deflate=通过')
        assert con.execute('SELECT count(*) FROM egress_log').fetchone()[0] == 0
    print('独立样本=20 压缩比拦截=limit 独立块保留=通过 混合嵌套=3 外发=0')


if __name__ == '__main__':
    try:
        with tempfile.TemporaryDirectory() as tmp:
            check(*(Path(s).resolve() for s in sys.argv[1:]), Path(tmp))
    except Exception as error:
        import traceback
        line = traceback.extract_tb(error.__traceback__)[-1].lineno
        sys.exit(f'7z 核对失败（{type(error).__name__}，行 {line}）')
