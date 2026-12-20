# SPDX-License-Identifier: AGPL-3.0-only
"""传入 CLI、生成的 Office 语料目录、LibreOffice 批量另存为六种 ODF 文件的目录。"""
from collections import Counter, defaultdict
from pathlib import Path
import json
import re
import subprocess
import sys
import tempfile

from check_office import actual, expected

HAN = '㐀-鿿豈-﫿'


def blocks(items):
    result = defaultdict(Counter)
    for key, line in items:
        text = re.sub(rf'(?<=[{HAN}])[^\S\n](?=[{HAN}])', '', line)
        result[key].update(word[i:i+4] for word in re.findall(f'[{HAN}]+', text)
                           for i in range(len(word)-3))
    return result


def check(cli, src, folder):
    total = 0
    for original, formats in [('docx', ['odt', 'ott']), ('xlsx', ['ods', 'ots']), ('pptx', ['odp', 'otp'])]:
        for ext in formats:
            files = sorted(folder.glob('*.' + ext))
            missing = count = positions = errors = 0
            for file in files:
                want = blocks(expected(src / f'{file.stem}.{original}'))
                got = blocks(actual(cli, file))
                errors += len(set(want) - set(got))
                positions += len(want)
                for loc, grams in want.items():
                    count += sum(grams.values())
                    missing += sum((grams - got[loc]).values())
            print(f'{ext} 文件={len(files)} 位置组={positions} 缺少位置={errors} 缺失四字片段={missing}/{count}', flush=True)
            if len(files) < 20 or not count or errors or missing * 100 >= count:
                raise ValueError
            total += len(files)
    with tempfile.TemporaryDirectory() as tmp:
        def run(*args):
            result = subprocess.run([cli, '--data', tmp, '--json', *args],
                                    check=True, capture_output=True, timeout=180)
            return json.loads(result.stdout)

        run('root', 'add', folder)
        report = run('index')
        if report['indexed'] != total or report['failed'] or run('index')['parsed']:
            raise ValueError
        print(f'已索引={total} 失败=0 重扫解析=0')


if __name__ == '__main__':
    try:
        check(*(Path(arg).resolve() for arg in sys.argv[1:]))
    except Exception as error:
        sys.exit(f'开放文档验证失败（{type(error).__name__}）')
