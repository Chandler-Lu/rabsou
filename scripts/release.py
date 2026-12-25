# SPDX-License-Identifier: AGPL-3.0-only
"""两个平台共用的发布构建设置。"""
import os
from pathlib import Path
import shutil
import subprocess


# 预发布构建可使用独立目录，保留已验证的旧版程序和配套运行库。
BUNDLE = Path(os.environ.get("RABSOU_RELEASE_DIR", "target/release")) / "bundle"


def prepare_build(target):
    # 同时处理 Rust 源码位置和 C/C++ 的 __FILE__，避免把本机构建路径带进成品。
    cargo = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")).resolve()
    paths = [(Path.home(), "/builder"), (cargo, "/cargo"), (Path.cwd(), ".")]
    flags = os.environ.get("CARGO_ENCODED_RUSTFLAGS", "").split("\x1f")
    flags = list(filter(None, flags))
    flags.extend(f"--remap-path-prefix={src}={dest}" for src, dest in paths)
    os.environ["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    os.environ["CARGO_PROFILE_RELEASE_STRIP"] = "symbols"
    for var in ("CFLAGS", "CXXFLAGS"):
        name = f"{var}_{target.replace('-', '_')}"
        extra = " ".join(f"-ffile-prefix-map={src}={dest}" for src, dest in paths if " " not in str(src))
        os.environ[name] = (os.environ.get(name, "") + " " + extra).strip()


def run(*args, cwd=None):
    subprocess.run(args, cwd=cwd, check=True)


def copy_licenses(destination, pdfium_licenses, runtime):
    shutil.copy("LICENSE", destination)
    shutil.copy("crates/text/UNICODE-LICENSE.txt", destination)
    shutil.copy("crates/index/PINYIN-LICENSE.txt", destination)
    shutil.copytree(pdfium_licenses, destination / "PDFium-LICENSES")
    for name in ("LICENSE", "ThirdPartyNotices.txt", "Privacy.md"):
        shutil.copy(runtime / name, destination / ("ONNXRuntime-" + name))
