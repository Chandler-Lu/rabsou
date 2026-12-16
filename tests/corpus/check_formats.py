# SPDX-License-Identifier: AGPL-3.0-only
"""用合成资料核对旧版 Office 兼容格式、OFD、网页、邮件、电子书及失败清单。"""
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from zipfile import ZipFile


def check(cli, samples, base):
    folder = base / 'docs'
    folder.mkdir()

    def run(*args):
        output = subprocess.run([cli, '--data', base / 'index', '--json', *args],
                                capture_output=True, timeout=135)
        assert output.returncode == 0
        return json.loads(output.stdout)

    for old, ext in [('doc', 'wps'), ('xls', 'et'), ('ppt', 'dps')]:
        shutil.copyfile(samples / ('00.' + old), folder / ('sample.' + ext))
    for ext in ('wps', 'et', 'dps', 'ofd'):
        (folder / ('broken.' + ext)).write_bytes(b'broken')
    marker = '合成样本'
    html = f'<h2>标题</h2><p>{marker}</p><script>脚本内容</script>'
    (folder / 'site.html').write_text(html, encoding='utf8')
    (folder / 'mail.eml').write_text('Subject: example\nContent-Type: text/plain; charset=utf-8\n\n' + marker, encoding='utf8')
    (folder / 'test.rtf').write_text(r'{\rtf1\ansi ' + ''.join(r'\u%d?' % ord(c) for c in marker) + '}')
    with ZipFile(folder / 'page.ofd', 'w') as package:
        package.writestr('Doc_0/Pages/Page_0/Content.xml',
                         f'<ofd:TextObject><ofd:TextCode>{marker}</ofd:TextCode></ofd:TextObject>')
    with ZipFile(folder / 'book.epub', 'w') as package:
        package.writestr('META-INF/container.xml', '<container><rootfile full-path="book.opf"/></container>')
        package.writestr('book.opf', '<package><manifest><item id="c" href="body.xhtml" media-type="application/xhtml+xml"/>'
                         '</manifest><spine><itemref idref="c"/></spine></package>')
        package.writestr('body.xhtml', html)

    run('root', 'add', folder)
    report = run('index')
    assert report['indexed'] == 8 and report['failed'] == 4
    assert sum(run('status')['reasons'].values()) == 4
    assert run('search', marker)['total'] == 5
    assert run('search', '脚本内容')['total'] == 0
    assert run('search', '备注第1页说明', '--ext', 'dps')['total'] == 1
    assert run('index')['parsed'] == 0
    print('兼容二进制文件=3 新格式正文命中=5 旧版备注命中=1 脚本命中=0 未索引=4 重扫解析=0')


if __name__ == '__main__':
    with tempfile.TemporaryDirectory() as directory:
        check(sys.argv[1], Path(sys.argv[2]), Path(directory))
