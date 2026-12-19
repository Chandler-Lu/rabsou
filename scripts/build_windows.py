# SPDX-License-Identifier: AGPL-3.0-only
"""用 LLVM-MinGW 交叉编译 Windows x64 便携版。"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from release import BUNDLE, copy_licenses, prepare_build, run


TARGET = "x86_64-pc-windows-gnullvm"


def copy_x64(source, folder):
    with source.open("rb") as file:
        if file.read(2) != b"MZ":
            raise ValueError(f"{source.name} 不是 Windows 可执行文件")
        file.seek(0x3C)
        file.seek(int.from_bytes(file.read(4), "little"))
        if file.read(6) != b"PE\0\0\x64\x86":
            raise ValueError(f"{source.name} 不是 x64 架构")
    shutil.copy(source, folder)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("pdfium", type=Path, help="Windows x64 的 pdfium.dll")
    parser.add_argument("licenses", type=Path, help="该 PDFium 构建所附的许可目录")
    parser.add_argument("--onnxruntime", type=Path, required=True, help="ONNX Runtime 1.31.0 的 Windows x64 目录")
    args = parser.parse_args()
    runtime = args.onnxruntime.resolve()
    library = args.pdfium.resolve()
    licenses = args.licenses.resolve()
    if library.name != "pdfium.dll" or not library.is_file() or not licenses.is_dir():
        parser.error("缺少 pdfium.dll 或许可目录")
    if (runtime / "VERSION_NUMBER").read_text().strip() != "1.31.0":
        parser.error("请提供 ONNX Runtime 1.31.0")

    os.chdir(Path(__file__).resolve().parents[1])
    prepare_build(TARGET)
    prefix = "x86_64-w64-mingw32-"
    suffix = TARGET.replace("-", "_")
    os.environ.setdefault("CARGO_TARGET_" + suffix.upper() + "_LINKER", prefix + "gcc")
    os.environ.setdefault("CC_" + suffix, prefix + "gcc")
    os.environ.setdefault("CXX_" + suffix, prefix + "g++")
    os.environ.setdefault("AR_" + suffix, prefix + "ar")
    run("npm", "run", "build", cwd="app")

    # 只为最终链接提供静态展开库，避免应用启动时依赖编译工具链的 libunwind.dll。
    source = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / TARGET / "release"
    unwind = Path(subprocess.check_output(
        [prefix + "gcc", "-print-file-name=libunwind.a"], text=True).strip()).resolve()
    static = source.parent / "static"
    static.mkdir(parents=True, exist_ok=True)
    shutil.copy(unwind, static)
    for package, binary in (("rabsou", "rabsou"), ("rabsou-cli", "rabsou-mcp")):
        features = ["--features", "tauri/custom-protocol"] if package == "rabsou" else []
        run("cargo", "rustc", "--release", "--locked", "--target", TARGET, "--bin", binary,
            *features, "-p", package, "--", "-L", f"native={static.resolve()}")
        imports = subprocess.check_output([prefix + "objdump", "-p", source / f"{binary}.exe"])
        if b"libunwind.dll" in imports.lower():
            raise ValueError(f"{binary} 未能静态链接 Windows 展开库")

    output = BUNDLE / "windows"
    output.mkdir(parents=True, exist_ok=True)
    destination = output / "RabSou"
    with tempfile.TemporaryDirectory(dir=output) as stage:
        payload = Path(stage) / "RabSou"
        payload.mkdir()
        copy_x64(source / "rabsou.exe", payload)
        copy_x64(source / "rabsou-mcp.exe", payload)
        copy_x64(source / "WebView2Loader.dll", payload)
        copy_x64(library, payload)
        for name in ("onnxruntime.dll", "onnxruntime_providers_shared.dll"):
            copy_x64(runtime / "lib" / name, payload)
        copy_licenses(payload, licenses, runtime)
        shutil.copy(unwind.parents[2] / "LICENSE.TXT", payload / "LLVM-LICENSE.txt")
        if destination.exists():
            destination.rename(Path(stage) / "previous")
        payload.rename(destination)
    print(destination)


if __name__ == "__main__":
    main()
