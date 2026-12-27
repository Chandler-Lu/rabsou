# SPDX-License-Identifier: AGPL-3.0-only
"""生成 40 张自写文字页作为流程校验，参数为临时目录和中文字体。"""
from pathlib import Path
import sys
from PIL import Image, ImageDraw, ImageFont

output = Path(sys.argv[1])
output.mkdir(parents=True, exist_ok=True)
lines = (Path(__file__).resolve().parents[2] / "assets/guide/01 试验日志.md").read_text(encoding="utf-8")
text = "".join(x.strip() for x in lines.splitlines() if x and not x.startswith("#"))
for index in range(40):
    size = [12, 16, 22, 30][index % 4]
    font = ImageFont.truetype(sys.argv[2], size)
    dark = index % 8 >= 4
    image = Image.new("RGB", (950, 620), "#17242a" if dark else "#ffffff")
    draw = ImageDraw.Draw(image)
    start = index * 3
    body = (text * 4)[start:start + 14 * 28]
    rows = [body[i:i+28] for i in range(0, len(body), 28)]
    for i, line in enumerate(rows):
        draw.text((30, 10 + i * 43), line, fill="#edf6f8" if dark else "#23343b", font=font)
    image.save(output / f"{index:02}.png")
    (output / f"{index:02}.txt").write_text("\n".join(rows), encoding="utf-8")
