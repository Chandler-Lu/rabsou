# SPDX-License-Identifier: AGPL-3.0-only
"""macOS 用 sips 生成测试图，真实本地模型索引。目录参数分别是合成样本、字体、CLI 和模型。"""
import json
import sqlite3
import subprocess
import sys
import tempfile
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont


def create(folder, font_path):
    folder.mkdir(parents=True, exist_ok=True)
    font = ImageFont.truetype(str(font_path), 40)
    with tempfile.TemporaryDirectory() as tmp:
        for i in range(20):
            image = Image.new('RGB', (800, 480) if i % 2 == 0 else (480, 800), 'white')
            draw = ImageDraw.Draw(image)
            draw.rectangle((0, 0, image.width, 32), fill='#ff0000')
            draw.rectangle((0, image.height-32, image.width, image.height), fill='#0000ff')
            draw.text((28, 130), f'测试资料编号{i:03}', fill='black', font=font)
            raw = Path(tmp)/'sample.png'
            image.save(raw)
            ext = 'heic' if i < 10 else 'heif'
            subprocess.run(['sips', '-s', 'format', 'heic', raw, '--out', folder/f'{i}.{ext}'],
                           check=True, capture_output=True)
    print('合成 HEIC=10 HEIF=10 横向=10 竖向=10')


def verify(folder, cli, models):
    with tempfile.TemporaryDirectory() as tmp:
        db = Path(tmp)
        def run(*args):
            return json.loads(subprocess.run([cli, '--data', db, '--json', *args], capture_output=True,
                                             check=True, timeout=300).stdout)
        run('root', 'add', folder)
        (db / 'models').mkdir(exist_ok=True)
        (db / 'models/pp-ocrv6').symlink_to(models, target_is_directory=True)
        report = run('index')
        print('已索引', report['indexed'], '识别页', report['ocr_pages'], '失败', report['failed'], flush=True)
        assert report['indexed'] == 20 and report['ocr_pages'] == 20 and not report['failed']
        count = run('search', '测试资料')['total']
        assert count == 20 and not run('index')['parsed']
        with sqlite3.connect(db/'main.db') as con:
            assert con.execute('SELECT count(*) FROM egress_log').fetchone()[0] == 0
        print('文字命中=20 重扫解析=0 外发=0')


if __name__ == '__main__':
    try:
        paths = [Path(p).resolve() for p in sys.argv[1:]]
        if len(paths) == 2:
            create(*paths)
        else:
            verify(*paths)
    except Exception as error:
        import traceback
        line = traceback.extract_tb(error.__traceback__)[-1].lineno
        sys.exit(f'HEIF 核对失败（{type(error).__name__}，行 {line}）')
