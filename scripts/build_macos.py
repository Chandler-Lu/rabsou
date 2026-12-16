# SPDX-License-Identifier: AGPL-3.0-only
"""从本地依赖构建供本机验证的 Apple 芯片应用与命令行工具。"""
import argparse
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile


def run(*args, cwd=None):
    subprocess.run(args, cwd=cwd, check=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("pdfium", type=Path, help="Apple 芯片的 libpdfium.dylib")
    parser.add_argument("licenses", type=Path, help="该 PDFium 构建所附的许可目录")
    parser.add_argument("--onnxruntime", type=Path, required=True, help="解压后的 ONNX Runtime 1.31.0 Apple 芯片目录")
    args = parser.parse_args()
    runtime = args.onnxruntime.resolve()
    ort = runtime / "lib/libonnxruntime.dylib"
    if not ort.is_file() or (runtime / "VERSION_NUMBER").read_text().strip() != "1.31.0":
        parser.error("请提供 ONNX Runtime 1.31.0")
    run("lipo", "-verify_arch", "arm64", ort)
    library = args.pdfium.resolve()
    licenses = args.licenses.resolve()
    if not library.is_file() or not licenses.is_dir():
        parser.error("缺少 PDFium 动态库或许可目录")

    os.chdir(Path(__file__).resolve().parents[1])
    config = json.loads(Path("app/src-tauri/tauri.conf.json").read_text())
    version = json.loads(Path("app/package.json").read_text())["version"]
    minimum = config["bundle"]["macOS"]["minimumSystemVersion"]
    target = "aarch64-apple-darwin"
    os.environ.update(MACOSX_DEPLOYMENT_TARGET=minimum, CARGO_PROFILE_RELEASE_STRIP="none")
    run("lipo", "-verify_arch", "arm64", library)
    run("npm", "run", "build", cwd="app")
    run("cargo", "build", "--release", "--locked", "--workspace", "--target", target,
        "--features", "tauri/custom-protocol")

    source = Path("target") / target / "release"
    release = Path("target/release")
    output = release / "bundle/macos"
    output.mkdir(exist_ok=True, parents=True)
    destination = output / "RabSou.app"
    with tempfile.TemporaryDirectory(dir=output) as stage:
        package = Path(stage) / destination.name
        contents = package / "Contents"
        resources = contents / "Resources"
        binary = config["mainBinaryName"]
        (contents / "MacOS").mkdir(parents=True)
        resources.mkdir()
        shutil.copy(source / binary, contents / "MacOS" / binary)
        shutil.copy("app/src-tauri/icons/icon.icns", resources)
        shutil.copy("LICENSE", resources)
        shutil.copy("crates/text/UNICODE-LICENSE.txt", resources)
        shutil.copytree(licenses, resources / "PDFium-LICENSES")
        dylib = resources / "libpdfium.dylib"
        shutil.copy(library, dylib)
        engine = resources / ort.name
        shutil.copy(ort, engine)
        for name in ("LICENSE", "ThirdPartyNotices.txt", "Privacy.md"):
            shutil.copy(runtime / name, resources / ("ONNXRuntime-" + name))
        run("codesign", "--force", "--sign", "-", engine)
        info = {
            "CFBundleIdentifier": config["identifier"],
            "CFBundleExecutable": binary,
            "CFBundleName": config["productName"],
            "CFBundleDisplayName": config["productName"],
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
            "CFBundleIconFile": "icon.icns",
            "CFBundleInfoDictionaryVersion": "6.0",
            "CFBundleDevelopmentRegion": "zh_CN",
            "LSMinimumSystemVersion": minimum,
            "NSHighResolutionCapable": True,
        }
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        run("codesign", "--force", "--sign", "-", dylib)
        run("codesign", "--force", "--sign", "-", package)
        run("codesign", "--verify", "--deep", "--strict", package)
        # 构建与校验均成功后再替换上一份本地产物。
        if destination.exists():
            destination.rename(Path(stage) / "previous.app")
        package.rename(destination)
    shutil.copy(source / "rabsou-cli", release)
    shutil.copy(destination / "Contents/Resources/libpdfium.dylib", release)
    shutil.copy(destination / "Contents/Resources/libonnxruntime.dylib", release)
    print(destination)


if __name__ == "__main__":
    main()
