"""用已知原文生成的 PDF 评测：漏检率与误接率。用法：evaluate.py <原文目录> <PDF 目录> <前缀...>"""
import collections, glob, os, re, sys, time
from multiprocessing import Pool
from reflow import reflow
H = '㐀-鿿豈-﫿'
def grams(t, n=4):
    t = re.sub(f'(?<=[{H}])[^\\S\n](?=[{H}])', '', t)       # 与检索语义一致：忽略汉字之间的空格（多个空格是原文表格的列间隔，保留）
    c = collections.Counter()
    for m in re.finditer(f'[{H}]+', t):
        s = m.group()
        for k in range(len(s) - n + 1): c[s[k:k + n]] += 1
    return c
def one(a):
    src, pdf = a; T = grams(open(src).read()); t0 = time.time(); X = reflow(pdf); E = grams(X)
    once = [g for g, c in T.items() if c == 1]
    return sum(g not in E for g in once), len(once), sum(c for g, c in E.items() if g not in T), sum(E.values()), time.time() - t0
if __name__ == '__main__':
    src, out = sys.argv[1:3]
    for pre in sys.argv[3:]:
        job = [(f'{src}/{os.path.basename(p)[len(pre) + 1:-4]}.txt', p) for p in sorted(glob.glob(f'{out}/{pre}_*.pdf'))]
        with Pool(2) as P: r = [sum(x) for x in zip(*P.map(one, job))]
        print(f'{pre}\t文件 {len(job)}\t漏检 {r[0]}/{r[1]} = {r[0] / r[1]:.2%}\t误接 {r[2]}/{r[3]} = {r[2] / r[3]:.2%}')
