# SPDX-License-Identifier: AGPL-3.0-only
"""本地持续集成入口。四份旧库、模型和合成文档由同一台测试机预先准备。"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def verify(args):
    output = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    suffix = ".exe" if os.name == "nt" else ""
    cli = output / "debug" / ("rabsou-cli" + suffix)
    recover = cli.parent / "examples" / ("check_upgrade" + suffix)
    examples = output / "release" / "examples"
    env = dict(os.environ, RABSOU_TEST_MODELS=str(args.models), RABSOU_REQUIRE_PDFIUM="1")

    def run(*command, cwd=ROOT):
        subprocess.run(command, cwd=cwd, env=env, check=True)

    run("cargo", "build", "--locked", "--offline", "-p", "rabsou-cli",
        "--bin", "rabsou-cli", "--example", "check_upgrade")
    run("cargo", "test", "--locked", "--offline", "--workspace", "--no-fail-fast")
    run("cargo", "test", "--locked", "--offline", "--workspace", "--lib", "--bins", "--test", "mcp",
        "--", "--ignored", "--test-threads=1")
    run(sys.executable, "tests/ranking/check_scores.py", cli)
    run(sys.executable, "tests/ranking/check_scores.py", "--v07", args.old)
    run(sys.executable, "tests/upgrade/verify.py", args.fixtures, "--current", cli, "--recover", recover)
    run("cargo", "build", "--locked", "--offline", "--release", "-p", "indexer",
        "--example", "check_pictures", "--example", "check_body")
    run(examples / ("check_pictures" + suffix), args.old, args.pictures, args.models)
    run(examples / ("check_body" + suffix), args.pictures)
    run("cargo", "build", "--locked", "--offline", "-p", "rabsou", "--example", "check_pages")
    with tempfile.TemporaryDirectory() as temp:
        pages = Path(temp) / "pages"
        run(recover.parent / ("check_pages" + suffix), pages)
        run(shutil.which("npm") or "npm", "run", "test:a11y", "--", str(pages), cwd=ROOT / "app")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for name in ["models", "fixtures", "pictures", "old"]:
        parser.add_argument("--" + name, type=Path, required=True)
    options = parser.parse_args()
    if not options.old.is_file() or not (options.models / "models" / "pp-ocrv6").is_dir():
        parser.error("需要 v0.7 发行配置的命令行程序和本地模型目录")
    for name in ["report.docx", "slides.pptx", "sample.epub", "sample.odt", "image.png"]:
        if not (options.pictures / name).is_file():
            parser.error("请先生成全部五种格式的合成测试资料")
    for kind in ("models", "fixtures", "pictures", "old"):
        setattr(options, kind, getattr(options, kind).resolve(strict=True))
    try:
        verify(options)
    except subprocess.CalledProcessError as error:
        sys.exit(f"回归中断，失败程序 {Path(error.cmd[0]).name}，退出码 {error.returncode}")
