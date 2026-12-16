"""可编辑 PDF 的文本整理：参考实现（SPDX-License-Identifier: AGPL-3.0-only）。

输入 PDF，输出规范文本：段落内换行接回，段落、标题、单元格之间保留一个 '\n'。
判断依据只有版面坐标和字号，不依赖语言模型。阈值都以当前行的字号 em 为单位。
"""
import ctypes, re, sys, unicodedata
from collections import Counter, defaultdict
from dataclasses import dataclass, field
import pypdfium2 as pdfium
import pypdfium2.raw as R

CJK = '、-ヿ㐀-䶿一-鿿豈-﫿！-｠'
is_cjk = re.compile(f'[{CJK}]').match
DROP = {'​', '‌', '‍', '⁠', '﻿', '­', '\0'}
RADICAL = {'⻅': '见', '⻆': '角', '⻓': '长', '⻔': '长', '⻘': '青', '⻚': '页', '⻛': '风', '⻜': '飞', '⻢': '马', '⻥': '鱼', '⻦': '鸟', '⻬': '齐', '⻮': '齿', '⻯': '龙', '⻩': '黄', '⻋': '车', '⻑': '长', '⻒': '长', '⺁': '厂', '⺃': '乚', '⺠': '民'}

def clean(c):
    """部分字体会把“工”映射成部首“⼯”，不转换就搜不到。"""
    if c in DROP: return ''
    o = ord(c)
    if c in RADICAL: return RADICAL[c]
    if 0x2F00 <= o <= 0x2FD5 or 0xF900 <= o <= 0xFAFF or 0xFB00 <= o <= 0xFB06: return unicodedata.normalize('NFKC', c)
    return c

@dataclass
class Seg:
    page: int; text: str; x0: float; x1: float; y: float; em: float; head: float
    top: float = 0; ph: float = 0; idx: int = 0; cols: list = field(default_factory=list)

OPEN, CLOSE = set('（(「『《〈【［[“‘{<'), set('，。、；：！？）)」』》〉】］]”’…,.;:!?}>/%·—-')
def head_width(cur):
    """行首不可拆分部分的宽度：单个汉字，或整个英文单词，连同不能与之分开的标点。"""
    k, n = 0, len(cur)
    while k < n:
        c = cur[k][0]; k += 1
        if k == n or cur[k][0].isspace(): break
        d = cur[k][0]
        if c in OPEN or d in CLOSE: continue
        if is_cjk(c) or is_cjk(d): break
    return cur[k - 1][2] - cur[0][1]

def segments(tp, page, ph):
    """按 PDFium 给出的字符顺序切成行；同一行里间隔超过 1 em 的视为不同单元格。"""
    out, cur = [], []
    n = R.FPDFText_CountChars(tp.raw)
    l, r, b, t = (ctypes.c_double() for _ in range(4))
    def flush():
        while cur and cur[-1][0].isspace(): cur.pop()
        while cur and cur[0][0].isspace(): cur.pop(0)
        if cur:
            vis = [c for c in cur if not c[0].isspace()]
            han = [c for c in vis if is_cjk(c[0])] or vis         # 行内代码字号常偏小，以汉字字号为准
            em = Counter(round(c[4], 1) for c in han).most_common(1)[0][0] or 1
            w = head_width(cur)
            out.append(Seg(page, ''.join(c[0] for c in cur), vis[0][1], max(c[2] for c in vis), vis[0][3], em, w, ph=ph, idx=cur[0][5]))
        cur.clear()
    for i in range(n):
        u = R.FPDFText_GetUnicode(tp.raw, i)
        c = chr(u) if 0 < u < 0x110000 else '�'
        if c in '\r\n': flush(); continue
        if c == '￾': c = '-'                           # PDFium 用 U+FFFE 表示行末连字符
        c = clean(c)
        if not c: continue
        if c.isspace():
            if cur: cur.append((' ', cur[-1][2], cur[-1][2], cur[-1][3], cur[-1][4], i))
            continue
        R.FPDFText_GetCharBox(tp.raw, i, l, r, b, t)
        ox, oy = ctypes.c_double(), ctypes.c_double()
        R.FPDFText_GetCharOrigin(tp.raw, i, ox, oy)
        em = R.FPDFText_GetFontSize(tp.raw, i)
        m = R.FS_MATRIX(); R.FPDFText_GetMatrix(tp.raw, i, m); em = abs(em * (m.d or 1)) or 1
        if cur and l.value - cur[-1][2] > 1.0 * max(em, cur[-1][4]): flush()
        if len(cur) > 1 and cur[-1][0] == ' ' and is_cjk(cur[-2][0]) and is_cjk(c) and l.value - cur[-2][2] < 0.5 * em:
            cur.pop()                                        # 两端对齐把字距拉开，PDFium 会误插空格
        cur.append((c, l.value, r.value, oy.value, em, i))
    flush()
    return out

def strip_running(pages):
    """去掉页眉页脚：首尾两行里，数字替换后在半数以上页面重复出现的行。"""
    key = lambda s: re.sub(r'\d+', '#', s.text)
    for pick in (lambda p: sorted(p, key=lambda s: -s.y), lambda p: sorted(p, key=lambda s: s.y)):
        for _ in range(3):
            tops = [pick(p)[0] if p else None for p in pages]
            c = Counter(key(s) for s in tops if s)
            for p, s in zip(pages, tops):
                if s and len(pages) >= 3 and c[key(s)] >= max(3, len(pages) * 0.5): p.remove(s)
    return pages

BULLET = re.compile(r'^\s*([•●○▪■◦·\-–—*]|[（(]?[0-9a-zA-Z一二三四五六七八九十]{1,3}[.、)）])')

def join_kind(a, b, pitch, right, bottom, topmost):
    """返回 True 表示 b 是 a 的续行。"""
    em, dy = max(a.em, b.em), a.y - b.y
    if a.page == b.page and abs(dy) <= 0.5 * em: return -0.5 * em < b.x0 - a.x1 < 0.35 * em   # 同一行被切开；否则是相邻单元格
    if abs(a.em - b.em) > 0.08 * em: return False            # 字号不同：标题与正文
    if a.x1 + b.head <= right - 0.6 * em: return False       # a 行还放得下 b 的开头，说明是主动换行
    if a.page == b.page and dy > 0.5 * em:                   # 正常的下一行
        if dy > max(1.25 * pitch, 2.2 * em): return False    # 段间距；1.5 倍行距约为 2.2 em
        indent = b.x0 - a.x0
        centered = abs((a.x0 + a.x1) - (b.x0 + b.x1)) < em
        return indent < 1.2 * em or centered or (bool(BULLET.match(a.text)) and indent < 4 * em)
    return bottom and topmost                                # 换栏或换页

def reflow(path_or_pages):
    doc = pdfium.PdfDocument(path_or_pages)
    pages = []
    for i, pg in enumerate(doc):
        tp = pg.get_textpage(); pages.append(segments(tp, i, pg.get_height())); tp.close(); pg.close()
    doc.close()
    segs = [s for p in strip_running(pages) for s in p]
    # 每种字号的常见行距
    gaps = defaultdict(Counter)
    for a, b in zip(segs, segs[1:]):
        d = a.y - b.y
        if a.page == b.page and abs(a.em - b.em) < .1 and 0.9 * a.em < d < 3 * a.em: gaps[round(a.em)][round(d, 1)] += 1
    by_page = defaultdict(list)
    for s in segs: by_page[s.page].append(s)
    over = lambda s, t: min(s.x1, t.x1) - max(s.x0, t.x0) > 0
    out = [segs[0].text] if segs else []
    run = [segs[0]] if segs else []
    for k in range(1, len(segs)):
        a, b = segs[k - 1], segs[k]
        g = gaps[round(a.em)]                                # 允许的行距：占比一成以上的最大行距
        pitch = max([d for d, c in g.items() if c >= 0.1 * sum(g.values()) and d <= 2.4 * a.em], default=1.6 * a.em)
        # a 所在文字块的右边界：向前向后取左边对齐、行距连续的行
        blk = [a]; j = k
        while j < len(segs) and segs[j].page == a.page and abs(segs[j].em - a.em) < .1 and 0 < segs[j - 1].y - segs[j].y <= 1.25 * pitch and abs(segs[j].x0 - a.x0) < 4 * a.em and len(blk) < 60: blk.append(segs[j]); j += 1
        j = k - 2
        while j >= 0 and segs[j].page == a.page and abs(segs[j].em - a.em) < .1 and 0 < segs[j].y - segs[j + 1].y <= 1.25 * pitch and abs(segs[j].x0 - a.x0) < 4 * a.em and len(blk) < 60: blk.append(segs[j]); j -= 1
        right = max(s.x1 for s in blk)
        if len(blk) < 2:                                     # 孤立的一行：参考本页同字号、左边对齐的行
            right = max([s.x1 for s in by_page[a.page] if abs(s.em - a.em) < .1 and abs(s.x0 - a.x0) < 3 * a.em] + [b.x1 if b.page != a.page else 0])
        moved = b.page != a.page or b.y > a.y + 0.5 * a.em
        # 栏底与栏顶：上下不再有正文；离得很远的孤立行视为没剔除干净的页眉页脚
        bottom = moved and not any(0.5 * a.em < a.y - s.y < 2.2 * pitch and over(s, a) for s in by_page[a.page]) and sum(s.y < a.y - 0.5 * a.em for s in by_page[a.page] if over(s, a)) <= 2
        topmost = moved and not any(0.5 * b.em < s.y - b.y < 2.2 * pitch and over(s, b) for s in by_page[b.page]) and sum(s.y > b.y + 0.5 * b.em for s in by_page[b.page] if over(s, b)) <= 2
        if join_kind(a, b, pitch, right, bottom, topmost):
            p, q = out[-1], b.text
            if p.endswith('-') and q[:1].islower() and len(p) > 1 and p[-2].isalpha(): out[-1] = p + q
            elif is_cjk(p[-1]) and is_cjk(q[0]): out[-1] = p + q
            else: out[-1] = p + ' ' + q
        else: out.append(b.text)
    return '\n'.join(out)

if __name__ == '__main__': sys.stdout.write(reflow(sys.argv[1]) + '\n')
