# SPDX-License-Identifier: AGPL-3.0-only
"""将本机开发签名的兔搜交由 Xcode 自动签名和公证，校验后生成 macOS ZIP。"""
import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import tempfile

from build_macos import sign_bundle, signing_identity
from release import BUNDLE


def checked(command, message):
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode:
        raise RuntimeError(message)
    return result.stdout.strip()


def check_input(package, version, identifier):
    info = plistlib.loads((package / "Contents/Info.plist").read_bytes())
    if (info.get("CFBundleIdentifier") != identifier or info.get("CFBundleExecutable") != "rabsou"
            or info.get("CFBundleVersion") != version or info.get("CFBundleShortVersionString") != version):
        raise ValueError("应用标识、主程序或版本与本次构建不符")
    if package.is_symlink() or any(item.is_symlink() for item in package.rglob("*")):
        raise ValueError("请使用构建脚本生成的独立应用包")
    checked(["codesign", "--verify", "--strict", "--deep", package], "应用签名校验失败")
    return info


def inspect_signature(item, team=None):
    result = subprocess.run(["codesign", "-d", "--verbose=4", item], capture_output=True, text=True)
    details = result.stderr
    match = re.search(r"^TeamIdentifier=([0-9A-Z]{10})$", details, re.MULTILINE)
    if result.returncode or not match:
        raise ValueError(f"无法确认 {item.name} 的签名团队")
    if team is not None:
        if (match[1] != team or "Authority=Developer ID Application:" not in details
                or "Timestamp=" not in details or "(runtime)" not in details):
            raise ValueError(f"{item.name} 的分发证书、团队、时间戳或加固运行时校验失败")
    return match[1]


def prepare(source, archive, info):
    """沿用原应用的签名团队，在独立副本上准备 Xcode 归档。"""
    identity = signing_identity()
    if identity == "-":
        raise ValueError("公证归档需要本机开发签名身份")
    team = inspect_signature(source)
    app = archive / "Products/Applications/RabSou.app"
    shutil.copytree(source, app, copy_function=shutil.copy)
    sdk = checked(["xcrun", "--sdk", "macosx", "--show-sdk-version"], "无法读取 SDK 版本")
    build = checked(["xcrun", "--sdk", "macosx", "--show-sdk-build-version"], "无法读取 SDK 构建号")
    xcode = checked(["xcrun", "xcodebuild", "-version"], "无法读取 Xcode 版本").splitlines()
    major, minor, patch = (list(map(int, xcode[0].split()[1].split("."))) + [0, 0])[:3]
    info = dict(info, CFBundleSupportedPlatforms=["MacOSX"], DTPlatformName="macosx",
                DTCompiler="com.apple.compilers.llvm.clang.1_0", DTPlatformVersion=sdk,
                DTSDKName="macosx" + sdk, DTSDKBuild=build, DTXcode=f"{major:02}{minor}{patch}",
                DTXcodeBuild=xcode[1].split()[-1],
                BuildMachineOSBuild=checked(["sw_vers", "-buildVersion"], "无法读取系统版本"))
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    sign_bundle(app, identity, hardened=True)
    if inspect_signature(app) != team:
        raise ValueError("本机签名团队与应用构建时不同")
    details = {k: info[k] for k in ["CFBundleIdentifier", "CFBundleVersion", "CFBundleShortVersionString"]}
    details.update(ApplicationPath="Applications/RabSou.app", Architectures=["arm64"],
                   SigningIdentity="Apple Development", Team=team)
    metadata = dict(ArchiveVersion=2, CreationDate=datetime.now(timezone.utc).replace(tzinfo=None), Name="RabSou",
                    SchemeName="RabSou", ApplicationProperties=details)
    (archive / "Info.plist").write_bytes(plistlib.dumps(metadata))
    return team


def submit(archive, team):
    # 仅提交 Developer ID 公证。Xcode 负责分发证书、安全时间戳和账号认证。
    options = dict(method="developer-id", destination="upload", signingStyle="automatic", teamID=team,
                   manageAppVersionAndBuildNumber=False, stripSwiftSymbols=False)
    with tempfile.TemporaryDirectory() as folder:
        config = Path(folder) / "export.plist"
        config.write_bytes(plistlib.dumps(options))
        checked(["xcrun", "xcodebuild", "-exportArchive", "-archivePath", archive,
                 "-exportOptionsPlist", config, "-exportPath", Path(folder) / "upload",
                 "-allowProvisioningUpdates"], "Xcode 提交失败，请检查开发者账户、证书权限和归档状态")


def verify_ticket(app):
    checked(["codesign", "--verify", "--deep", "--strict", app], "应用分发签名验证失败")
    checked(["xcrun", "stapler", "validate", app], "应用缺少有效的公证票据")
    checked(["spctl", "--assess", "--type", "execute", app], "未通过 Gatekeeper 评估")


def finish(archive, output, version, identifier):
    """只查询同一次提交的票据。等待或校验失败时保留归档，供下次继续。"""
    meta = plistlib.loads((archive / "Info.plist").read_bytes())
    distributions = meta.get("Distributions", [])
    if (len(distributions) != 1 or distributions[0].get("uploadDestination") != "Developer ID"
            or distributions[0].get("uploadEvent", {}).get("state") != "success"):
        raise ValueError("该归档缺少唯一且上传成功的 Developer ID 提交记录")
    team = meta["ApplicationProperties"]["Team"]
    packages = list((archive / "Submissions").glob("*/RabSou.app"))
    if len(packages) != 1:
        raise ValueError("无法确定本次公证对应的签名应用")
    submitted = packages[0]
    check_input(submitted, version, identifier)
    for path in [submitted, submitted / "Contents/MacOS/rabsou-mcp", submitted / "Contents/Resources/libpdfium.dylib",
                 submitted / "Contents/Resources/libonnxruntime.dylib"]:
        inspect_signature(path, team)

    # 对已提交的签名副本附加票据。ZIP 自身无法附加票据，需在封装后重新解压核验。
    with tempfile.TemporaryDirectory(dir=output.parent) as folder:
        app = Path(folder) / submitted.name
        shutil.copytree(submitted, app, copy_function=shutil.copy)
        checked(["xcrun", "stapler", "staple", app],
                "暂未取得公证票据，请核对 Apple 处理状态和网络，稍后用 finish 继续")
        verify_ticket(app)
        candidate = Path(folder) / output.name
        checked(["ditto", "-c", "-k", "--keepParent", "--sequesterRsrc", app, candidate], "应用打包失败")
        unpacked = Path(folder) / "unpacked"
        checked(["ditto", "-x", "-k", candidate, unpacked], "无法解压公证后的应用")
        verify_ticket(unpacked / app.name)
        candidate.replace(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["submit", "finish"], help="提交给 Apple，或获取票据并封装已有提交")
    parser.add_argument("--archive", type=Path, help="提交和获取票据时使用同一份 .xcarchive")
    parser.add_argument("--output", type=Path, default=Path("target/release"), help="正式 ZIP 保存目录")
    args = parser.parse_args()
    os.chdir(Path(__file__).resolve().parents[1])
    version = json.loads(Path("app/package.json").read_text())["version"]
    identifier = json.loads(Path("app/src-tauri/tauri.conf.json").read_text())["identifier"]
    output = args.output / f"RabSou-{version}-macOS.zip"
    archive = args.archive or BUNDLE.parent / f"RabSou-{version}.xcarchive"
    if output.exists():
        parser.error("该版本的正式 ZIP 已存在，请选择其他输出目录")
    try:
        if args.action == "submit":
            if archive.exists():
                parser.error("归档已存在，请核对上次提交并使用 finish 获取票据")
            source = BUNDLE / "macos/RabSou.app"
            info = check_input(source, version, identifier)
            # 归档准备失败时允许更正签名配置后重试。上传开始后保留原归档。
            archive.parent.mkdir(parents=True, exist_ok=True)
            with tempfile.TemporaryDirectory(dir=archive.parent) as folder:
                staged = Path(folder) / archive.name
                team = prepare(source, staged, info)
                staged.rename(archive)
            submit(archive, team)
            print("已提交 Apple 公证。处理完成后请使用 finish 获取票据。")
        else:
            output.parent.mkdir(parents=True, exist_ok=True)
            finish(archive, output, version, identifier)
            print(f"已通过 Apple 公证、票据和 Gatekeeper 校验。正式包为 {output}")
    except (OSError, subprocess.CalledProcessError, KeyError, plistlib.InvalidFileException):
        parser.error("请检查本机开发工具、应用包和 Xcode 归档")
    except (RuntimeError, ValueError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
