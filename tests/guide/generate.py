# SPDX-License-Identifier: AGPL-3.0-only
"""用标准库生成六份自写示例。文档内无外部链接、媒体文件、宏或作者信息。"""
from pathlib import Path
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED
from xml.sax.saxutils import escape

out = Path(__file__).resolve().parents[2] / "assets" / "guide"
out.mkdir(parents=True, exist_ok=True)
note = "兔搜示例资料 · 电池材料试验 · 虚构数据"
(out / "01 试验日志.md").write_text(f"""# 七月试验日志

{note}

## 7 月 8 日 · 收样

高温组的电解液样品分为青竹、白桦两批。青竹用圆点标签，白桦用方形标签。样品编号和颜色记录在《样品清单》中。

## 7 月 10 日 · 复核

白桦批次的高温观察记录里缺了一项外观描述。记录员找到了电解液留样的纸质登记卡，补录为“浅黄色”。本周例会决定保留修改前后的两份记录。
""", encoding="utf-8")
(out / "02 交接便签.txt").write_text(f"""{note}

给下一班的同事

高温组电解液的登记表已经核对完毕。青竹组有两瓶，编号为 Q01 和 Q02。白桦组的一瓶标为 B01。

明天整理高温试验台账时，请将电解液外观的复核日期填入最后一列。白桦组的原始登记卡放在蓝色资料夹里。
""", encoding="utf-8")

# 采用标准中文 CID 字体名。Unicode 映射随文件保存，字体由阅读器提供。
lines = ["样品复核报告", note, "高温组电解液观察结果",
         "青竹 Q01 与 Q02 两份电解液的外观记录均为无色透明。",
         "白桦 B01 的登记卡记录为浅黄色，与复核记录一致。",
         "高温试验的记录完整性", "三份样品均可追溯到登记卡，复核日期为七月十日。"]
ops = []
for i, line in enumerate(lines):
    size = [24, 11, 16, 13, 13, 16, 13][i]
    y = [752, 715, 632, 592, 563, 486, 446][i]
    ops.append(f"BT /F {size} Tf 0.06 0.29 0.26 rg 54 {y} Td <{line.encode('utf-16-be').hex()}> Tj ET")
text = "\n".join(ops)
cmap = """/CIDInit /ProcSet findresource begin 12 dict begin begincmap
/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def
/CMapName /Sample def /CMapType 2 def
1 begincodespacerange <0000> <FFFF> endcodespacerange
1 beginbfrange <0000> <FFFF> <0000> endbfrange
endcmap CMapName currentdict /CMap defineresource pop end end"""


def stream(body):
    return f"<< /Length {len(body)} >>\nstream\n{body}\nendstream"


objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F 4 0 R >> >> /Contents 6 0 R >>",
    "<< /Type /Font /Subtype /Type0 /BaseFont /STSong-Light /Encoding /UniGB-UCS2-H /DescendantFonts [5 0 R] /ToUnicode 7 0 R >>",
    "<< /Type /Font /Subtype /CIDFontType0 /BaseFont /STSong-Light /CIDSystemInfo << /Registry (Adobe) /Ordering (GB1) /Supplement 4 >> /DW 1000 >>",
    stream(text), stream(cmap),
]
pdf = "%PDF-1.4\n"
xref = ["0000000000 65535 f "]
for i, obj in enumerate(objects, 1):
    xref.append(f"{len(pdf):010d} 00000 n ")
    pdf += f"{i} 0 obj\n{obj}\nendobj\n"
start = len(pdf)
pdf += f"xref\n0 {len(xref)}\n" + "\n".join(xref)
pdf += f"\ntrailer\n<< /Size {len(xref)} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
(out / "03 复核报告.pdf").write_bytes(pdf.encode("ascii"))

ns = "http://schemas.openxmlformats.org"
office = ns + "/officeDocument/2006/relationships"


def package(filename, parts, links):
    types = f'<Types xmlns="{ns}/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>'
    files = {}
    for name, kind, body in parts:
        types += f'<Override PartName="/{name}" ContentType="application/vnd.openxmlformats-officedocument.{kind}+xml"/>'
        files[name] = body
    files["[Content_Types].xml"] = types + "</Types>"
    for name, rels in {"_rels/.rels": [("officeDocument", parts[0][0])], **links}.items():
        rel = f'<Relationships xmlns="{ns}/package/2006/relationships">'
        for i, (kind, target) in enumerate(rels, 1):
            rel += f'<Relationship Id="rId{i}" Type="{office}/{kind}" Target="{target}"/>'
        files[name] = rel + "</Relationships>"
    with ZipFile(out / filename, "w") as archive:
        for name, body in files.items():
            archive.writestr(ZipInfo(name), '<?xml version="1.0" encoding="UTF-8"?>' + body, compress_type=ZIP_DEFLATED)


paragraphs = ["材料组例会纪要", note, "七月十一日 · 样品记录复盘",
              "高温试验的三份电解液样品都完成了复核。白桦样品少填的一格已在七月十日补齐。",
              "会议决定", "下周交接时，将高温组和常温组分栏。电解液样品编号保留原来的字母前缀。"]
body = ""
for n, line in enumerate(paragraphs):
    size = [40, 20, 28, 24, 28, 24][n]
    body += f'<w:p><w:pPr><w:spacing w:after="240"/></w:pPr><w:r><w:rPr><w:sz w:val="{size}"/></w:rPr><w:t>{escape(line)}</w:t></w:r></w:p>'
package("04 例会纪要.docx", [("word/document.xml", "wordprocessingml.document.main",
        f'<w:document xmlns:w="{ns}/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>')], {})

s = ns + "/spreadsheetml/2006/main"
rows = [["编号", "批次", "试验分组", "电解液外观", "复核日期"],
        ["Q01", "青竹", "高温组", "无色透明", "7月10日"], ["Q02", "青竹", "高温组", "无色透明", "7月10日"],
        ["B01", "白桦", "高温组", "浅黄色", "7月10日"], ["备注", "虚构数据", "高温试验", "电解液留样", "已复核"]]
body = ""
for i, row in enumerate(rows, 1):
    cells = "".join(f'<c r="{col}{i}" t="inlineStr"><is><t>{value}</t></is></c>' for col, value in zip("ABCDE", row))
    body += f'<row r="{i}">{cells}</row>'
package("05 样品清单.xlsx", [
    ("xl/workbook.xml", "spreadsheetml.sheet.main", f'<workbook xmlns="{s}" xmlns:r="{office}"><sheets><sheet name="样品记录" sheetId="1" r:id="rId1"/></sheets></workbook>'),
    ("xl/worksheets/sheet1.xml", "spreadsheetml.worksheet", f'<worksheet xmlns="{s}"><cols><col min="1" max="5" width="18" customWidth="1"/></cols><sheetData>{body}</sheetData></worksheet>'),
], {"xl/_rels/workbook.xml.rels": [("worksheet", "worksheets/sheet1.xml")]})

p = ns + "/presentationml/2006/main"
a = ns + "/drawingml/2006/main"
group = '<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>'
slides = [["材料组周报", "本周完成三份高温组电解液的外观复核。", "青竹两份无色透明，白桦一份浅黄色。"],
          ["下周安排", "高温组和常温组将分栏登记。", "交接电解液留样时，按编号核对原始卡片。"]]
ids = "".join(f'<p:sldId id="{255+i}" r:id="rId{i}"/>' for i in (1, 2))
parts = [("ppt/presentation.xml", "presentationml.presentation.main",
          f'<p:presentation xmlns:p="{p}" xmlns:r="{office}"><p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx="9144000" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>')]
for i, slide in enumerate(slides, 1):
    shapes = group
    for j, line in enumerate(slide + [note]):
        size = [3200, 2000, 2000, 1400][j]
        top = [800000, 2450000, 3250000, 5600000][j]
        shapes += f"""<p:sp><p:nvSpPr><p:cNvPr id="{j+2}" name="文字{j+1}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
<p:spPr><a:xfrm><a:off x="630000" y="{top}"/><a:ext cx="8000000" cy="760000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="zh-CN" sz="{size}"><a:solidFill><a:srgbClr val="124F44"/></a:solidFill></a:rPr><a:t>{line}</a:t></a:r></a:p></p:txBody></p:sp>"""
    parts.append((f"ppt/slides/slide{i}.xml", "presentationml.slide",
                  f'<p:sld xmlns:p="{p}" xmlns:a="{a}"><p:cSld><p:spTree>{shapes}</p:spTree></p:cSld></p:sld>'))
package("06 材料组周报.pptx", parts, {"ppt/_rels/presentation.xml.rels": [("slide", f"slides/slide{i}.xml") for i in (1, 2)]})
