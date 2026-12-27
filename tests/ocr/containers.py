# SPDX-License-Identifier: AGPL-3.0-only
"""从自制的幻灯片取同一张图，放入 ODT、EPUB 和工作簿测试夹具。"""
from pathlib import Path
import sys
from zipfile import ZipFile

folder = Path(sys.argv[1])
with ZipFile(folder / "slides.pptx") as deck:
    png = deck.read("ppt/media/image1.png")
(folder / "image.png").write_bytes(png)
with ZipFile(folder / "sample.odt", "w") as book:
    book.writestr("mimetype", "application/vnd.oasis.opendocument.text")
    book.writestr("META-INF/manifest.xml", """<manifest:manifest
 xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">
 <manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.text"/>
 <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
 <manifest:file-entry manifest:full-path="Pictures/a.png" manifest:media-type="image/png"/>
 </manifest:manifest>""")
    book.writestr("content.xml", """<o:document-content
 xmlns:o="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
 xmlns:t="urn:oasis:names:tc:opendocument:xmlns:text:1.0"
 xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
 xmlns:xlink="http://www.w3.org/1999/xlink">
 <o:body><o:text><t:p>图文样本<d:frame><d:image xlink:href="Pictures/a.png"/></d:frame></t:p>
 </o:text></o:body></o:document-content>""")
    book.writestr("Pictures/a.png", png)
with ZipFile(folder / "sample.epub", "w") as book:
    book.writestr("mimetype", "application/epub+zip")
    book.writestr("META-INF/container.xml", """<container version="1.0"
 xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles>
 <rootfile full-path="OPS/book.opf" media-type="application/oebps-package+xml"/>
 </rootfiles></container>""")
    book.writestr("OPS/book.opf", """<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
 <manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/>
 <item id="img" href="a.png" media-type="image/png"/></manifest>
 <spine><itemref idref="a"/></spine></package>""")
    book.writestr("OPS/a.xhtml", """<html xmlns="http://www.w3.org/1999/xhtml">
 <head><title>图文样本</title></head><body><p>图文样本<img src="a.png" alt=""/></p></body></html>""")
    book.writestr("OPS/a.png", png)
