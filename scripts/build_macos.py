# SPDX-License-Identifier: AGPL-3.0-only
"""构建 Apple 芯片应用和命令行工具。"""
import argparse
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import tempfile

from release import BUNDLE, copy_licenses, prepare_build, run


def signing_identity():
    """本机可固定签名证书。未配置的机器继续使用临时签名。"""
    identity = os.environ.get("RABSOU_MACOS_SIGN_IDENTITY")
    if identity is None:
        path = Path.home() / "Library/Application Support/RabSouBuild/macos-signing-identity"
        try:
            identity = path.read_text(encoding="ascii")
        except FileNotFoundError:
            return "-"
    identity = identity.strip().upper()
    if identity == "-":
        return identity
    if not re.fullmatch(r"[0-9A-F]{40}", identity):
        raise ValueError("macOS 签名身份应为 40 位证书指纹")
    identities = subprocess.check_output(
        ["security", "find-identity", "-v", "-p", "codesigning"], text=True
    )
    if not re.search(rf"^\s*\d+\)\s+{identity}\s", identities, re.MULTILINE | re.IGNORECASE):
        raise ValueError("找不到指定的有效签名身份，请检查证书及对应私钥")
    return identity


def sign_bundle(package, identity, *, hardened=False):
    """本机先签动态库和 MCP，再签应用。公证归档另启加固运行时。"""
    resources = package / "Contents/Resources"
    options = ["--options", "runtime"] if hardened else []
    for item in (resources / "libpdfium.dylib", resources / "libonnxruntime.dylib",
                 package / "Contents/MacOS/rabsou-mcp", package):
        signed = subprocess.run(
            ["codesign", "--force", "--timestamp=none", *options, "--sign", identity, item],
            capture_output=True,
        )
        if signed.returncode:
            raise RuntimeError(f"{item.name} 签名失败，请检查钥匙串是否已解锁并允许 codesign 使用私钥")
        verify = ["codesign", "--verify", "--strict"]
        if item == package:
            verify.append("--deep")
        if identity != "-":
            verify.extend(["-R", f'=certificate leaf = H"{identity}"'])
        if subprocess.run([*verify, item], capture_output=True).returncode:
            raise RuntimeError(f"{item.name} 未通过签名和证书校验")
    print("已验证临时签名" if identity == "-" else "已验证应用、MCP 程序及两份动态库的指定证书签名")


def verify_deployment_target(path, minimum):
    """核对 arm64 的实际部署目标，防止旧构建缓存或预编译库抬高系统要求。"""
    def version(value):
        parts = tuple(map(int, value.split(".")))
        return parts + (0,) * (3 - len(parts))

    run("lipo", "-verify_arch", "arm64", path)
    output = subprocess.check_output(
        ["xcrun", "vtool", "-arch", "arm64", "-show-build", path], text=True
    )
    match = re.search(r"platform\s+MACOS\s+minos\s+([\d.]+)", output)
    if not match:
        raise ValueError(f"无法确认 {path.name} 的 arm64 macOS 最低版本")
    required = match.group(1)
    if version(required) > version(minimum):
        raise ValueError(f"{path.name} 要求 macOS {required}，高于发布目标 {minimum}")
    print(f"{path.name} 最低 macOS {required}")


def compact_library(source, resources):
    def exports(path):
        return sorted(subprocess.check_output(["nm", "-gUj", path]).splitlines())

    target = resources / source.name
    shutil.copyfile(source, target)
    target.chmod(0o755)
    if subprocess.run(["codesign", "-d", target], stderr=subprocess.DEVNULL).returncode == 0:
        run("codesign", "--remove-signature", target)
    run("xcrun", "strip", "-x", "-S", target)
    if exports(source) != exports(target):
        raise ValueError(f"{source.name} 精简前后的导出符号不一致")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("pdfium", type=Path, help="Apple 芯片的 libpdfium.dylib")
    parser.add_argument("licenses", type=Path, help="该 PDFium 构建所附的许可目录")
    parser.add_argument("--onnxruntime", type=Path, required=True, help="解压后的 ONNX Runtime 1.31.0 Apple 芯片目录")
    args = parser.parse_args()
    identity = signing_identity()
    runtime = args.onnxruntime.resolve()
    ort = runtime / "lib/libonnxruntime.dylib"
    if not ort.is_file() or (runtime / "VERSION_NUMBER").read_text().strip() != "1.31.0":
        parser.error("请提供 ONNX Runtime 1.31.0")
    library = args.pdfium.resolve()
    licenses = args.licenses.resolve()
    if library.name != "libpdfium.dylib" or not library.is_file() or not licenses.is_dir():
        parser.error("缺少 PDFium 动态库或许可目录")
    if not any(item.is_file() and item.stat().st_size for item in licenses.rglob("*")):
        parser.error("PDFium 许可目录中没有有效文件")

    os.chdir(Path(__file__).resolve().parents[1])
    config = json.loads(Path("app/src-tauri/tauri.conf.json").read_text())
    version = json.loads(Path("app/package.json").read_text())["version"]
    minimum = config["bundle"]["macOS"]["minimumSystemVersion"]
    target = "aarch64-apple-darwin"
    prepare_build(target)
    os.environ["MACOSX_DEPLOYMENT_TARGET"] = minimum
    for item in (library, ort):
        verify_deployment_target(item, minimum)
    run("npm", "run", "build", cwd="app")
    run("cargo", "build", "--release", "--locked", "--workspace", "--target", target,
        "--features", "tauri/custom-protocol")

    source = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / target / "release"
    binary = config["mainBinaryName"]
    for name in (binary, "rabsou-mcp", "rabsou-cli"):
        verify_deployment_target(source / name, minimum)
    release = BUNDLE.parent
    output = BUNDLE / "macos"
    output.mkdir(exist_ok=True, parents=True)
    destination = output / "RabSou.app"
    with tempfile.TemporaryDirectory(dir=output) as stage:
        package = Path(stage) / destination.name
        contents = package / "Contents"
        resources = contents / "Resources"
        (contents / "MacOS").mkdir(parents=True)
        resources.mkdir()
        shutil.copy(source / binary, contents / "MacOS" / binary)
        shutil.copy(source / "rabsou-mcp", contents / "MacOS" / "rabsou-mcp")
        shutil.copy("app/src-tauri/icons/icon.icns", resources)
        copy_licenses(resources, licenses, runtime)
        compact_library(library, resources)
        compact_library(ort, resources)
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
            "CFBundleDevelopmentRegion": "en",
            "CFBundleLocalizations": ["zh-Hans", "zh-Hant", "en", "ja"],
            "LSMinimumSystemVersion": minimum,
            "NSHighResolutionCapable": True,
        }
        (contents / "Info.plist").write_bytes(plistlib.dumps(info))
        sign_bundle(package, identity)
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
