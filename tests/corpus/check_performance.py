# SPDX-License-Identifier: AGPL-3.0-only
"""交替运行同一例程的新旧发布构建。传两版 check_parse 或 check_scale 和它们共用的参数。"""
from collections import defaultdict
from statistics import median
import subprocess
import sys


def check(old, new, *args):
    search = len(args) == 1
    counts = {}
    samples = [defaultdict(list), defaultdict(list)]
    totals = [[], []]
    # 每轮对换先后次序。检索例程内每次测五遍，解析例程内每次测一遍。
    for i in range(4 if search else 8):
        for version in ((0, 1) if i % 2 == 0 else (1, 0)):
            p = subprocess.run([(old,new)[version], *args], capture_output=True, timeout=180, check=True)
            digests = dict(line.split() for line in p.stderr.decode().splitlines()) if search else {}
            rows = p.stdout.decode().splitlines()
            assert len(rows) == (10 if search else 3)
            runs = []
            for row in rows:
                key,*values = row.split()
                signature = values[:3] + ([digests[key]] if search else [])
                assert counts.setdefault(key, signature) == signature, f'第 {key} 组结果有变化'
                times = list(map(int,values[3:]))
                assert len(times) == (5 if search else 1)
                samples[version][key].extend(times)
                runs.append(times)
            totals[version].extend(map(sum,zip(*runs)))
    ok = True
    for key in [*counts,'total']:
        a,b = (median(totals[i] if key == 'total' else samples[i][key]) for i in (0,1))
        print(key,*counts.get(key,[])[:2],a,b,f'{b/a-1:+.2%}',flush=True)
        ok &= b <= 1.05*a
    assert ok, '耗时增长超过 5%'
    print('结果一致 每版次数',len(totals[0]),'各组耗时增幅均在 5% 内')


if __name__ == '__main__':
    try:
        check(*sys.argv[1:])
    except AssertionError as error:
        sys.exit(str(error))
    except Exception as error:
        sys.exit(f'基准失败（{type(error).__name__}）')
