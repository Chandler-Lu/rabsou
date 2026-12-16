# SPDX-License-Identifier: AGPL-3.0-only
"""确定性合成文字页，生成已知四字词、图片及无文字层 PDF。"""
from pathlib import Path
import sys
from PIL import Image, ImageDraw, ImageFont

output = Path(sys.argv[1])
output.mkdir(parents=True, exist_ok=True)
font = ImageFont.truetype(sys.argv[2], 48)
lines = [
    "本次研究关注高温电解液与电池材料之间的相互作用",
    "实验人员通过改变环境温度记录电压变化和循环次数",
    "质量检测需要按照操作流程逐项核对样品编号和重量",
    "生产车间的空气湿度与设备运行状态应当每天记录",
    "不同批次的试验数据已经归入相应项目的工作目录",
    "图书馆工作人员正在整理新到的中文期刊以及图册",
    "城市公共交通系统根据客流变化调整车辆运行时间",
    "学校开设自然科学课程鼓励孩子观察植物生长过程",
    "工程技术人员计划下周完成现场测量和施工图审查",
    "历史文献的数字化保存有助于读者查找原始资料",
    "春季的山谷逐渐回暖河岸两侧开满了金黄色的野花",
    "会议结束以后各个小组分别整理记录并提交工作计划",
]
image = Image.new("RGB", (1400, 1120), "white")
draw = ImageDraw.Draw(image)
for i, line in enumerate(lines):
    draw.text((65, 45 + 84*i), line, fill="black", font=font)
(output / "expected.txt").write_text("\n".join(lines), encoding="utf8")
image.save(output / "sample.webp", lossless=True)
image.save(output / "sample.png")
image.save(output / "sample.pdf", resolution=200, quality=97)
