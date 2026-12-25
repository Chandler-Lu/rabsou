# SPDX-License-Identifier: AGPL-3.0-only
"""使用合成签名和提交记录核对公证流程，不访问真实账号或网络。"""
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
import notarize_macos as mac


TEAM = "TESTTEAM01"
IDENTIFIER = "example.test"
VERSION = "0.6.0"


class NotarizationTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.archive = self.root / "RabSou.xcarchive"
        self.app = self.archive / "Submissions/fixture/RabSou.app"
        (self.app / "Contents").mkdir(parents=True)
        self.output = self.root / "RabSou.zip"
        self.info = {"CFBundleIdentifier": IDENTIFIER, "CFBundleExecutable": "rabsou",
                     "CFBundleVersion": VERSION, "CFBundleShortVersionString": VERSION}
        (self.app / "Contents/Info.plist").write_bytes(plistlib.dumps(self.info))
        record = dict(uploadDestination="Developer ID", uploadEvent=dict(state="success"))
        metadata = dict(ApplicationProperties=dict(Team=TEAM), Distributions=[record])
        (self.archive / "Info.plist").write_bytes(plistlib.dumps(metadata))

    def test_no_upload_of_mismatched_app_or_symlinks(self):
        with patch.object(mac, "checked") as run:
            for version, bundle in [("0.5.0", IDENTIFIER), (VERSION, "other.test")]:
                with self.assertRaises(ValueError):
                    mac.check_input(self.app, version, bundle)
            (self.app / "linked").symlink_to(self.root)
            with self.assertRaises(ValueError):
                mac.check_input(self.app, VERSION, IDENTIFIER)
            run.assert_not_called()

    def test_archive_hardens_every_component(self):
        with patch.object(mac.subprocess, "run") as run:
            run.return_value = subprocess.CompletedProcess([], 0)
            mac.sign_bundle(self.app, "AB" * 20, hardened=True)
            signatures = [c.args[0] for c in run.call_args_list if "--sign" in c.args[0]]
            self.assertEqual([cmd[-1].name for cmd in signatures],
                             ["libpdfium.dylib", "libonnxruntime.dylib", "rabsou-mcp", "RabSou.app"])
            for cmd in signatures:
                self.assertEqual(cmd[cmd.index("--options") + 1], "runtime")

    def test_prepare_keeps_original_and_checks_team(self):
        def tool(command, message):
            return "Xcode 27.3\nBuild version 123" if command[-1] == "-version" else "27.3"

        with patch.object(mac, "signing_identity", return_value="-"), self.assertRaises(ValueError):
            mac.prepare(self.app, self.root / "no-team", self.info)
        with patch.object(mac, "signing_identity", return_value="AB" * 20), \
                patch.object(mac, "inspect_signature", side_effect=[TEAM, TEAM, TEAM, "OTHER12345"]), \
                patch.object(mac, "sign_bundle") as sign, patch.object(mac, "checked", side_effect=tool):
            dest = self.root / "new.xcarchive"
            self.assertEqual(mac.prepare(self.app, dest, self.info), TEAM)
            new_app = dest / "Products/Applications/RabSou.app"
            sign.assert_called_once_with(new_app, "AB" * 20, hardened=True)
            self.assertEqual(plistlib.loads((dest / "Info.plist").read_bytes())["ApplicationProperties"]["Team"], TEAM)
            self.assertNotIn("DTXcode", plistlib.loads((self.app / "Contents/Info.plist").read_bytes()))
            with self.assertRaises(ValueError):
                mac.prepare(self.app, self.root / "other.xcarchive", self.info)

    def test_automatic_upload_only_for_developer_id(self):
        def check(command, message):
            self.assertIn("-allowProvisioningUpdates", command)
            self.assertIn("-exportArchive", command)
            config = plistlib.loads(command[command.index("-exportOptionsPlist") + 1].read_bytes())
            self.assertEqual(config["method"], "developer-id")
            self.assertEqual(config["destination"], "upload")
            self.assertEqual(config["teamID"], TEAM)
            self.assertEqual(config["signingStyle"], "automatic")
            self.assertFalse(config["manageAppVersionAndBuildNumber"])
        with patch.object(mac, "checked", side_effect=check) as run:
            mac.submit(self.archive, TEAM)
            run.assert_called_once()

    def test_distribution_identity_runtime_and_secure_timestamp_required(self):
        info = f"flags=0x10000(runtime)\nAuthority=Developer ID Application: 测试\nTimestamp=123\nTeamIdentifier={TEAM}\n"
        with patch.object(mac.subprocess, "run") as run:
            run.return_value = subprocess.CompletedProcess([], 0, stderr=info)
            self.assertEqual(mac.inspect_signature(self.app, TEAM), TEAM)
            for field in ["Timestamp=", "Developer ID Application:", "(runtime)", TEAM]:
                run.return_value = subprocess.CompletedProcess([], 0, stderr=info.replace(field, ""))
                with self.assertRaises(ValueError):
                    mac.inspect_signature(self.app, TEAM)

    def test_ambiguous_submission_is_not_packaged(self):
        (self.archive / "Submissions/extra/RabSou.app").mkdir(parents=True)
        with patch.object(mac, "checked") as run, self.assertRaises(ValueError):
            mac.finish(self.archive, self.output, VERSION, IDENTIFIER)
        run.assert_not_called()

    def test_failed_upload_and_other_distribution_methods_are_rejected(self):
        for channel, state in [("Developer ID", "failed"), ("App Store Connect", "success")]:
            metadata = dict(Distributions=[dict(uploadDestination=channel, uploadEvent=dict(state=state))])
            (self.archive / "Info.plist").write_bytes(plistlib.dumps(metadata))
            with patch.object(mac, "checked") as run, self.assertRaises(ValueError):
                mac.finish(self.archive, self.output, VERSION, IDENTIFIER)
            run.assert_not_called()

    def finish(self, stop=None):
        commands = []

        def run(command, message):
            commands.append(command)
            if command[:3] == ["xcrun", "stapler", "staple"] and stop == "pending":
                raise RuntimeError(message)
            if command[:2] == ["ditto", "-c"]:
                command[-1].write_bytes(b"fixture")
            if command[0] == "spctl" and "unpacked" in command[-1].parts and stop == "gatekeeper":
                raise RuntimeError(message)
        with patch.object(mac, "inspect_signature") as sign, patch.object(mac, "checked", side_effect=run):
            mac.finish(self.archive, self.output, VERSION, IDENTIFIER)
            self.assertEqual(sign.call_count, 4)
        return commands

    def test_ticket_before_repacking_and_verification_after_extraction(self):
        commands = self.finish()
        self.assertEqual(self.output.read_bytes(), b"fixture")
        self.assertEqual([c[2] for c in commands if c[0] == "xcrun"], ["staple", "validate", "validate"])
        self.assertEqual([c[0] for c in commands],
                         ["codesign", "xcrun", "codesign", "xcrun", "spctl", "ditto", "ditto", "codesign", "xcrun", "spctl"])
        self.assertIn("unpacked", commands[-1][-1].parts)

    def test_pending_or_blocked_submission_never_publishes(self):
        for stop in ["pending", "gatekeeper"]:
            with self.assertRaises(RuntimeError):
                self.finish(stop)
            self.assertFalse(self.output.exists())
            self.assertTrue(self.app.exists())


if __name__ == "__main__":
    unittest.main()
