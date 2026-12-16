"""生成带标准答案的测试文件。SPDX-License-Identifier: AGPL-3.0-only

用法：make_corpus.py <中文 Markdown 目录> <输出目录> [文件数，默认 30]
输出：src/NN.txt 是原文；pdf/{office,gov,chrome,twocol}_NN.pdf 是四种版式；office/ 是六种 Office 格式。
需要：pandoc、LibreOffice（soffice）、Chrome（google-chrome），以及 python-docx、python-pptx、openpyxl。
语料：github.com/kubernetes/website 的 content/zh-cn/docs（CC BY 4.0），入库时要附出处。
"""
import glob, os, random, re, shutil, subprocess, sys
from docx import Document
from docx.enum.text import WD_ALIGN_PARAGRAPH
from docx.shared import Pt
from openpyxl import Workbook
from pptx import Presentation

HAN = re.compile('[㐀-鿿]')
FROM = 'markdown+east_asian_line_breaks-raw_tex-tex_math_dollars-raw_html'
TWO = '<style>body{max-width:none!important;columns:2;column-gap:24px;font-size:12px}pre,code{white-space:pre-wrap;word-break:break-all}</style></head>'
run = lambda *a: subprocess.run(a, check=True, capture_output=True, timeout=600)

def clean(t):
    for p, f in ((r'^---.*?\n---\n', re.S), (r'<!--.*?-->', re.S), (r'\{\{.*?\}\}', re.S), (r'```.*?```', re.S), (r'\{#.*?\}', 0), (r'!\[.*?\]\(.*?\)', 0)): t = re.sub(p, '', t, flags=f)
    return t

def official(src, dst):
    """公文版式：首行缩进两字、1.5 倍行距、两端对齐、页眉页脚。"""
    d = Document(src)
    for p in d.paragraphs:
        p.paragraph_format.line_spacing = 1.5
        if p.style.name in ('Body Text', 'First Paragraph'):
            f = p.paragraph_format; f.first_line_indent, f.space_before, f.space_after = Pt(24), Pt(0), Pt(0); p.alignment = WD_ALIGN_PARAGRAPH.JUSTIFY
            for r in p.runs: r.font.size = Pt(12)
    s = d.sections[0]; s.header.paragraphs[0].text = '某某项目建设方案'; s.footer.paragraphs[0].text = '内部资料'
    d.save(dst)

def main(md, out, n):
    out = os.path.abspath(out); tmp = f'{out}/tmp'
    for d in ('src', 'pdf', 'office', 'tmp/gov'): os.makedirs(f'{out}/{d}', exist_ok=True)
    files = sorted(f for f in glob.glob(f'{md}/**/*.md', recursive=True) if os.path.isfile(f) and 12000 < os.path.getsize(f) < 60000)
    random.Random(3).shuffle(files)
    docs = []
    for f in files:
        t = clean(open(f, encoding='utf8').read())
        if len(HAN.findall(t)) > 1800: docs.append(t)
        if len(docs) == n: break
    for i, t in enumerate(docs):
        k = f'{i:02d}'; open(f'{tmp}/{k}.md', 'w', encoding='utf8').write(t)
        run('pandoc', '-f', FROM, '-t', 'plain', '--wrap=none', f'{tmp}/{k}.md', '-o', f'{out}/src/{k}.txt')
        run('pandoc', '-f', FROM, f'{tmp}/{k}.md', '-o', f'{out}/office/{k}.docx')
        run('pandoc', '-f', FROM, '-s', '--metadata', 'title=文档', f'{tmp}/{k}.md', '-o', f'{tmp}/{k}.html')
        official(f'{out}/office/{k}.docx', f'{tmp}/gov/{k}.docx')
        html = open(f'{tmp}/{k}.html', encoding='utf8').read(); open(f'{tmp}/{k}_2.html', 'w', encoding='utf8').write(html.replace('</head>', TWO))
        for pre, page in (('chrome', k), ('twocol', f'{k}_2')):
            run('google-chrome', '--headless', '--no-sandbox', '--disable-gpu', f'--print-to-pdf={out}/pdf/{pre}_{k}.pdf', f'file://{tmp}/{page}.html')
        lines = [l.strip() for l in open(f'{out}/src/{k}.txt', encoding='utf8') if len(l.strip()) > 6][:60]
        p = Presentation()
        for j in range(0, len(lines), 6):
            s = p.slides.add_slide(p.slide_layouts[1]); s.shapes.title.text = lines[j][:40]; s.placeholders[1].text = '\n'.join(lines[j + 1:j + 6]); s.notes_slide.notes_text_frame.text = f'备注第{j // 6 + 1}页说明'
        p.save(f'{out}/office/{k}.pptx')
        w = Workbook(); ws = w.active; ws.title = '数据表1'      # 第一行故意留空，用来检查单元格地址
        for r, l in enumerate(lines): ws.cell(r + 2, r % 5 + 1, l)
        w.save(f'{out}/office/{k}.xlsx')
    for sub, pre in ((f'{out}/office', 'office'), (f'{tmp}/gov', 'gov')):
        run('soffice', '--headless', '--convert-to', 'pdf', '--outdir', f'{tmp}/{pre}_pdf', *sorted(glob.glob(f'{sub}/*.docx')))
        for f in glob.glob(f'{tmp}/{pre}_pdf/*.pdf'): shutil.move(f, f'{out}/pdf/{pre}_{os.path.basename(f)}')
    for new, old in (('docx', 'doc'), ('pptx', 'ppt'), ('xlsx', 'xls')):
        run('soffice', '--headless', '--convert-to', old, '--outdir', f'{out}/office', *sorted(glob.glob(f'{out}/office/*.{new}')))
    shutil.rmtree(tmp)

if __name__ == '__main__': main(sys.argv[1], sys.argv[2], int(sys.argv[3]) if len(sys.argv) > 3 else 30)
