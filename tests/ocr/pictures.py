# SPDX-License-Identifier: AGPL-3.0-only
"""用 Pillow、python-pptx、python-docx 生成取图测试资料。参数为输出目录和本地中文字体。"""
from io import BytesIO
from pathlib import Path
from random import Random
import sys
from PIL import Image, ImageDraw, ImageFont
from docx import Document
from docx.shared import Inches
from pptx import Presentation

out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
font = ImageFont.truetype(sys.argv[2], 36)
random = Random(8)


def picture(n, rows):
    # 随机像素区控制压缩后大小，各图上方的自写文字供逐字核对。
    image = Image.new("RGB", (960, 180 + rows), "white")
    draw = ImageDraw.Draw(image)
    draw.text((40, 30), f"电池材料试验  第 {n + 1:03} 组", fill="black", font=font)
    draw.text((40, 93), f"高温电解液观察记录  样品编号 R{n + 1:03}", fill="black", font=font)
    image.paste(Image.frombytes("RGB", (960, rows), random.randbytes(960 * rows * 3)), (0, 180))
    stream = BytesIO()
    image.save(stream, format="PNG")
    stream.seek(0)
    return stream


deck = Presentation()
for i in range(70):
    slide = deck.slides.add_slide(deck.slide_layouts[6])
    slide.shapes.add_textbox(Inches(1), 0, Inches(8), Inches(1)).text = f"材料样品观察记录 {i + 1}"
    slide.shapes.add_picture(picture(i, 486), Inches(1), Inches(1), Inches(8))
deck.save(out / "slides.pptx")
doc = Document()
for i in range(45):
    doc.add_paragraph(f"电池材料试验记录 {i + 1}")
    doc.add_picture(picture(i, 381), width=Inches(5))
doc.save(out / "report.docx")
# 重复图、小尺寸图与正常图相邻，检查跳过后序号和锚点。
doc = Document()
doc.add_paragraph("正文先行测量")
same = picture(0, 1)
for width in [5, 5, 0.1]:
    doc.add_picture(same, width=Inches(width))
for i in range(1, 6):
    doc.add_picture(picture(i, 1), width=Inches(5))
doc.save(out / "cache.docx")
