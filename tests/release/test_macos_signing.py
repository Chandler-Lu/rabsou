# SPDX-License-Identifier: AGPL-3.0-only
"""用合成指纹核对本机签名选择和发布前验证，不访问真实的钥匙串。"""
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
import build_macos as mac


IDENTITY = "AB" * 20
LIST = f'  1) {"CD" * 20} "同名证书"\n  2) {IDENTITY} "同名证书"\n'
VARIABLE = "RABSOU_MACOS_SIGN_IDENTITY"


class SigningTest(unittest.TestCase):
    def test_default_local_and_override(self):
        with tempfile.TemporaryDirectory() as folder, patch.dict(os.environ, {"HOME": folder}):
            os.environ.pop(VARIABLE, None)
            with patch.object(mac.subprocess, "check_output", return_value=LIST) as lookup:
                self.assertEqual(mac.signing_identity(), "-")
                lookup.assert_not_called()
                config = Path(folder) / "Library/Application Support/RabSouBuild/macos-signing-identity"
                config.parent.mkdir(parents=True)
                config.write_text(IDENTITY.lower() + "\n")
                self.assertEqual(mac.signing_identity(), IDENTITY)
                os.environ[VARIABLE] = "-"
                self.assertEqual(mac.signing_identity(), "-")
                lookup.assert_called_once()

    def test_invalid_or_unavailable_identity_stops_build(self):
        for value in ("", "同名证书", IDENTITY[:39], "EF" * 20):
            with self.subTest(value=value), patch.dict(os.environ, {VARIABLE: value}):
                with patch.object(mac.subprocess, "check_output", return_value=LIST):
                    with self.assertRaises(ValueError):
                        mac.signing_identity()

    def test_sign_and_check_each_item_before_signing_outer_app(self):
        app = Path("RabSou.app")
        with patch.object(mac.subprocess, "run") as run:
            run.return_value.returncode = 0
            mac.sign_bundle(app, IDENTITY)
        calls = [call.args[0] for call in run.call_args_list]
        self.assertEqual(len(calls), 8)
        for i, name in enumerate(("libpdfium.dylib", "libonnxruntime.dylib", "rabsou-mcp", "RabSou.app")):
            sign, verify = calls[2 * i:2 * i + 2]
            self.assertEqual(sign[-1].name, name)
            self.assertEqual(sign[-1], verify[-1])
            self.assertEqual(sign[sign.index("--sign") + 1], IDENTITY)
            self.assertIn("--timestamp=none", sign)
            self.assertIn("--strict", verify)
            self.assertIn(f'=certificate leaf = H"{IDENTITY}"', verify)
            self.assertEqual("--deep" in verify, i == 3)

    def test_early_failure_keeps_outer_app_unsigned(self):
        for failure in (1, 2):
            with patch.object(mac.subprocess, "run") as run:
                run.side_effect = [
                    mac.subprocess.CompletedProcess([], int(step == failure))
                    for step in (1, 2)
                ]
                with self.assertRaises(RuntimeError):
                    mac.sign_bundle(Path("RabSou.app"), IDENTITY)
                self.assertEqual(run.call_count, failure)


if __name__ == "__main__":
    unittest.main()
