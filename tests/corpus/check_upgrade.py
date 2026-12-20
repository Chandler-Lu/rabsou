# SPDX-License-Identifier: AGPL-3.0-only
"""传入 v0.4 和 v0.5 CLI、六类 Office 目录、PDF 目录、本地 OCR 模型与字体。仅创建临时测试库。"""
from compression import zstd
import json
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile

from check_embedded import enable_embedded, generate


def check(old, new, office, pdfs, model, font, work):
    root = work/'docs'
    db = work/'db'
    generate(work, font)
    for ext in ('docx','xlsx','pptx','doc','xls','ppt'):
        for i in range(30):
            name = f'{i:02}.{ext}'
            shutil.copyfile(office/name,root/name)
    for prefix in ('office','gov','chrome','twocol'):
        for i in range(30):
            name = f'{prefix}_{i:02}.pdf'
            shutil.copyfile(pdfs/name,root/name)
    for i in range(40):
        (root/f'{i}.txt').write_text(f'迁移核对内容{i}',encoding='utf8')
    (root/'new.ipynb').write_text(json.dumps({'cells':[{'source':'新增笔记内容'}]}))

    def run(cli, *args):
        result = subprocess.run([cli, '--data', db, '--json', *args],capture_output=True,
                                check=True,timeout=600)
        return json.loads(result.stdout)

    def snapshot(version):
        with sqlite3.connect(db/'main.db') as conn:
            assert conn.execute("SELECT value FROM meta WHERE key='schema_version'").fetchone() == (str(version),)
            assert not conn.execute('PRAGMA foreign_key_check').fetchall()
            assert conn.execute('SELECT count(*) FROM egress_log').fetchone() == (0,)
            return {key:(name,tid,parser,v,zstd.decompress(body).decode() if body else None)
                    for key,name,tid,parser,v,body in conn.execute(
                        'SELECT f.id,f.name,f.text_id,t.parser,t.parser_version,t.body '
                        'FROM files f LEFT JOIN texts t ON t.id=f.text_id')}

    def results(cli):
        found = {}
        for term,options in [('迁移核对内容',[]),('正文定位',[]),('项目',[]),('测试资料',[]),
                             ('(?s)\\A.', ['--regex'])]:
            result = run(cli,'search',term,*options,'--limit','1000')
            assert len(result['hits']) == result['total']
            found[term] = {h['fileId'] for h in result['hits']}
        return found

    run(old,'root','add',root)
    (db/'models').mkdir(exist_ok=True)
    (db/'models/pp-ocrv6').symlink_to(model,target_is_directory=True)
    first = run(old,'index')
    before = snapshot(1)
    hits = results(old)
    print('升级前',len(before),'解析失败',first['failed'],'各查询命中',*[len(x) for x in hits.values()],flush=True)
    assert len(before) == 350 and len(hits['正文定位']) == 10 and len(hits['迁移核对内容']) == 40
    assert results(new) == hits
    snapshot(1)
    # 此用例覆盖选择识别内嵌图片时的迁移和全文命中。
    enable_embedded(db)
    report = run(new,'index')
    after = snapshot(2)
    now = results(new)
    print('升级后',len(after),'解析',report['parsed'],'识别图片',report['ocr_pages'],
          '失败',report['failed'],'各查询命中',*[len(x) for x in now.values()],flush=True)
    assert len(after) == 351 and before.keys() <= after.keys()
    assert all(found <= now[term] for term,found in hits.items())
    unchanged = upgraded = 0
    for key,(name,tid,parser,version,body) in before.items():
        new_name,new_tid,new_parser,new_version,new_body = after[key]
        assert name == new_name and parser == new_parser
        if parser in ('office','legacy'):
            assert version == 1 and new_version == 2
            assert all(line in new_body for line in body.splitlines())
            upgraded += 1
        else:
            assert tid == new_tid and body == new_body
            unchanged += 1
    assert unchanged == 160 and upgraded == 190
    assert len(now['测试资料']) == 10 and report['ocr_pages'] == 50
    assert run(new,'search','新增笔记内容')['total'] == 1
    assert not run(new,'index')['parsed']
    print('原文件行保留=350 Office 升级=190 PDF 与文本复用=160 新增笔记=1 旧命中丢失=0 重扫解析=0 外发=0')


if __name__ == '__main__':
    try:
        with tempfile.TemporaryDirectory() as tmp:
            check(*(Path(p).resolve() for p in sys.argv[1:]), Path(tmp))
    except Exception as error:
        import traceback
        line = traceback.extract_tb(error.__traceback__)[-1].lineno
        sys.exit(f'升级核对失败（{type(error).__name__}，行 {line}）')
