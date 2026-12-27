# SPDX-License-Identifier: AGPL-3.0-only
"""独立按合成文件计算分数和完整顺序，只从索引库读取文件编号。"""
import argparse
from contextlib import closing
from dataclasses import dataclass
import json
import math
import os
from pathlib import Path
import re
import sqlite3
import subprocess
import sys
import tempfile
import unicodedata


@dataclass(frozen=True)
class File:
    id: int
    name: str
    body: str
    ext: str
    mtime: int
    size: int


@dataclass(frozen=True)
class Query:
    text: str
    # 预先写明期望的匹配式和必需组，独立于被测程序的语法分析。
    terms: tuple
    groups: tuple = ((0,),)
    exclude: str = ''
    flags: tuple = ()
    exts: tuple = ()


QUERIES = [
    Query('计划', ('计[^\\S\\n]*划',)),
    Query('计划 OR 报告', ('计[^\\S\\n]*划', '报告'), ((0, 1),)),
    Query('计划 报告 OR 上海 -草案', ('计[^\\S\\n]*划', '报告', '上海'),
          ((0,), (1, 2)), '草案'),
    Query('报告', ('报告',), exts=('txt', 'md')),
    Query('set', (r'(?<![a-zA-Z0-9_])set(?![a-zA-Z0-9_])',), flags=('--word',)),
    Query('Node', ('Node',), flags=('--case',)),
    Query(r'计划|报告\d+', (r'计划|报告\d+',), flags=('--regex',)),
    Query('*.txt OR *.md', (r'^.*\.txt$', r'^.*\.md$'), ((0, 1),), flags=('--name-only',)),
    Query('报告', ('报告',), flags=('--name-only',)),
    Query('报告', ('报告',), exts=('log',)),
    Query('完全没有的关键词', ('完全没有的关键词',)),
]
SORTS = ('default', 'score', 'size', 'mtime', 'type')


def generate(root):
    # 同正文多副本、同名不同内容、同分不同时间、无正文、长短文、不同字节宽度。
    values = [
        ('计划.txt', '无关正文'),
        ('计划计划.md', '计划 计划 上海 报告3'),
        ('副本.txt', '计划 计划 上海 报告3'),
        ('报告.md', '计划 计划 上海 报告3'),
        ('计划.md', 'x' * 900 + '😀'),
        ('高频.csv', '计划' * 33),
        ('词间空白.TXT', '计\t划 计划 报告1 报告2'),
        ('计划-报告.log', ''),
        ('报告.log', ''),
        ('报告.txt', '报告 报告 😀 e\u0301'),
        ('草案.txt', '计划 报告 上海'),
        ('SET.md', 'set set_x reset 使用set命令'),
        ('set.txt', 'Set SET node'),
        ('Node.md', 'Node node 计划 报告'),
        ('无关.json', '😀' * 64),
        ('Makefile', '计划'),
    ]
    for i in range(68):
        values.append((f'同名.{"txt" if i % 2 else "md"}',
                       '计划' * (1 + i % 4) + '🙂' * (i % 5) + '\n上海'))
    originals = {}
    for i, (name, body) in enumerate(values):
        directory = root / str(i)
        directory.mkdir()
        path = directory / name
        path.write_bytes(body.encode())
        stamp = 1735689600 + (i % 19) * 3600
        os.utime(path, (stamp, stamp))
        originals[path.relative_to(root).as_posix()] = unicodedata.normalize('NFC', body)
    return originals


def reference(files, query, legacy):
    flags = 0 if '--case' in query.flags else re.IGNORECASE
    terms = [re.compile(pattern, flags) for pattern in query.terms]
    scope = [f for f in files if not query.exts or f.ext in query.exts]
    verified = []
    for f in scope:
        body = '' if '--name-only' in query.flags else f.body
        if query.exclude and (query.exclude in f.name or query.exclude in body):
            continue
        names = [bool(term.search(f.name)) for term in terms]
        counts = [len(term.findall(body)) for term in terms]
        if all(any(names[i] or counts[i] for i in group) for group in query.groups):
            verified.append((f, names, counts))

    n = len(scope)
    average = sum(len(f.body) for f in scope) / n if n else 0
    weights = []
    for i in range(len(terms)):
        if legacy or '--regex' in query.flags:
            df = sum(bool(ns[i] or cs[i]) for _, ns, cs in verified)
        else:
            # 该组样本的索引候选可由短词直接求出。先计算每个词的独立文档频率，
            # 再核对排除、大小写和全词。名称与正文在同一文件内只计一次。
            candidate = (re.compile(re.escape(query.text), re.IGNORECASE)
                         if '--case' in query.flags or '--word' in query.flags else terms[i])
            df = sum(bool(terms[i].search(f.name) or
                          ('--name-only' not in query.flags and candidate.search(f.body)))
                     for f in scope)
        weights.append(math.log(1 + (n - df + 0.5) / (df + 0.5)))
    rows = {}
    for f, names, counts in verified:
        score = 0
        for weight, in_name, tf in zip(weights, names, counts):
            if tf:
                length = len(f.body)
                score += weight * tf * (1.2 + 1) / (tf + 1.2 * (1 - 0.75 + 0.75 * length / average))
            if in_name:
                score += 1.5 * weight
        rows[f.id] = (f, score, any(names), sum(counts))
    return rows


def ordered(rows, key, asc):
    # 稳定排序先排次要字段，最后排主字段。
    ids = sorted(rows)
    if key == 'default':
        ids.sort(key=lambda i: rows[i][0].mtime, reverse=True)
    if key in ('default', 'type', 'score'):
        ids.sort(key=lambda i: rows[i][1], reverse=key == 'type' or not asc)
    if key == 'default':
        ids.sort(key=lambda i: rows[i][2], reverse=True)
    elif key != 'score':
        attr = 'ext' if key == 'type' else key
        ids.sort(key=lambda i: getattr(rows[i][0], attr), reverse=not asc)
    return ids


def check(cli, base, legacy):
    root, data = base / 'files', base / 'index'
    root.mkdir()
    originals = generate(root)

    def run(*args):
        result = subprocess.run([cli, '--data', data, '--json', *args],
                                check=True, capture_output=True, timeout=60)
        return json.loads(result.stdout)

    run('root', 'add', root)
    report = run('index')
    if (report['indexed'], report['failed']) != (len(originals) - 2, 2):
        raise ValueError('建库数量异常')
    files = []
    with closing(sqlite3.connect(data / 'main.db')) as db:
        for file_id, rel in db.execute('SELECT id,rel_path FROM files'):
            path = root / rel
            stat = path.stat()
            files.append(File(file_id, path.name, originals[Path(rel).as_posix()],
                              path.suffix[1:].lower(), stat.st_mtime_ns // 1_000_000, stat.st_size))
    if len(files) != len(originals):
        raise ValueError('文件清单不完整')

    checked = orders = 0
    maximum = 0.0
    for number, q in enumerate(QUERIES):
        expected = reference(files, q, legacy)
        args = ['search', q.text, *q.flags]
        if q.exts:
            args.extend(['--ext', ','.join(q.exts)])
        for sort in SORTS:
            for asc in (False, True):
                result = run(*args, '--limit', '200', '--sort', sort, *(['--asc'] if asc else []))
                hits = result['hits']
                ids = [hit['fileId'] for hit in hits]
                if result['total'] != len(expected) or ids != ordered(expected, sort, asc):
                    raise ValueError(f'第 {number+1} 组 {sort} 升序={asc} 顺序或总数不符')
                orders += 1
                for hit in hits:
                    f, score, name_hit, count = expected[hit['fileId']]
                    if (hit['count'], hit['nameHit'], hit['mtime'], hit['size'], hit['ext']) != (
                            count, name_hit, f.mtime, f.size, f.ext):
                        raise ValueError(f'文件编号 {f.id} 命中或元数据不符')
                    delta = abs(hit['score'] - score)
                    if not delta < 0.0001:
                        raise ValueError(f'文件编号 {f.id} 分数误差超限')
                    maximum = max(maximum, delta)
                    checked += 1

    for args, sort, asc, limit in [
        ([], 'default', False, 50),
        (['--asc'], 'default', True, 50),
        (['--sort', 'size', '--asc', '--limit', '3'], 'size', True, 3),
    ]:
        expected = reference(files, QUERIES[0], legacy)
        result = run('search', QUERIES[0].text, *args)
        if result['total'] != len(expected) or [h['fileId'] for h in result['hits']] != ordered(expected, sort, asc)[:limit]:
            raise ValueError('默认排序或截取顺序不符')
    print(f'生成文件={len(files)} 查询组={len(QUERIES)} 排序组合={orders} 逐条比对={checked}')
    print(f'分数最大绝对误差={maximum:.12g} 顺序不一致=0 默认排序和条数限制通过')


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument("cli", type=Path)
    parser.add_argument("--v07", action="store_true", help="按 v0.7 的交集频率公式复核旧版")
    options = parser.parse_args()
    try:
        with tempfile.TemporaryDirectory() as tmp:
            program = options.cli.resolve()
            if os.name == 'nt' and program.suffix != '.exe':
                program = program.with_suffix('.exe')
            check(program, Path(tmp), options.v07)
    except ValueError as error:
        if type(error) is ValueError:
            sys.exit(str(error))
        sys.exit('比对数据格式错误')
    except Exception as error:
        sys.exit(f'排序检查失败（{type(error).__name__}）')
