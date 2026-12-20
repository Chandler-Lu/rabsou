# SPDX-License-Identifier: AGPL-3.0-only
"""传入 check_members 和 7zz。只向临时目录写入合成文件。"""
import subprocess
import sys
import tempfile
from pathlib import Path
from zipfile import ZipFile
from PIL import Image


def pdf():
    stream = b'BT /F1 16 Tf 20 100 Td (ArchivePreview test document for reading text inside archives) Tj ET'
    objects = [
        b'<< /Type /Catalog /Pages 2 0 R >>',
        b'<< /Type /Pages /Count 1 /Kids [3 0 R] >>',
        b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 800 200] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
        b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
        b'<< /Length %d >>\nstream\n%s\nendstream' % (len(stream), stream)]
    output = b'%PDF-1.4\n'
    refs = b'0000000000 65535 f \n'
    for i, obj in enumerate(objects, 1):
        refs += b'%010d 00000 n \n' % len(output)
        output += b'%d 0 obj\n%s\nendobj\n' % (i, obj)
    return output + b'xref\n0 6\n' + refs + b'trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF' % len(output)


def check(example, seven, folder):
    (folder / '附件').mkdir()
    (folder / '预览.pdf').write_bytes(pdf())
    Image.new('RGB', (320, 160), 'green').save(folder / '图样.png')
    with ZipFile(folder / '内层.zip', 'w') as nested:
        nested.write(folder / '图样.png', '图集/图样.png')
    inputs = ['附件/报价.txt', '预览.pdf', '内层.zip']
    for name, body in [('合同', '归档资料正文'), ('改写', '归档资料改写')]:
        (folder / inputs[0]).write_text(body)
        with ZipFile(folder / (name + '.zip'), 'w') as outer:
            for path in inputs:
                outer.write(folder / path, path)
        subprocess.run([seven, 'a', '-ms=on', name + '.7z', *inputs],
                       capture_output=True, check=True, cwd=folder)
    return subprocess.run([example, folder], timeout=180).returncode


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as tmp:
        sys.exit(check(*(Path(p).resolve() for p in sys.argv[1:]), Path(tmp)))
