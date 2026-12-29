"""Unit tests for scripts/dev_publish.py and scripts/dev_sign.py."""
from pathlib import Path
import json
import io
from contextlib import redirect_stderr
import tempfile
import unittest
import dev_publish as dp
import dev_sign as ds


class DevPublishTests(unittest.TestCase):
    def test_inspect_distinguishes_404_first_publish_from_api_errors_and_parses_state(self):
        exists, assets, state = dp.inspect_dev_release(lambda _a: (1, "HTTP/2.0 404 Not Found\r\n\r\n{}", "HTTP 404"))
        self.assertEqual((exists, assets, state), (False, set(), {}))

        notes = dp.format_release_notes("a" * 40, 100, {"x64": (100, 500)})
        body = json.dumps({"body": notes, "assets": [{"name": "WinRust-x64-run100-500.exe"}, {"name": "dev-manifest-x64.txt"}]})
        exists, assets, state = dp.inspect_dev_release(lambda _a: (0, f"HTTP/2.0 200 OK\r\n\r\n{body}", ""))
        self.assertEqual((exists, state), (True, {"x64": (100, 500)}))
        self.assertIn("WinRust-x64-run100-500.exe", assets)

        bad_state = json.dumps({"body": "<!-- winrust-dev-state: {broken -->", "assets": []})
        for bad in [
            (1, "HTTP/2.0 500 Internal Server Error\r\n\r\n", "server error"),
            (1, "HTTP/2.0 403 Forbidden\r\n\r\n", "rate limit"),
            (1, "HTTP/2.0 429 Too Many Requests\r\n\r\n", "too many"),
            (1, "", "connection timed out"),
            (0, "HTTP/2.0 200 OK\r\n\r\nnot-json", ""),
            (0, f"HTTP/2.0 200 OK\r\n\r\n{bad_state}", ""),
        ]:
            with self.assertRaises(RuntimeError):
                dp.inspect_dev_release(lambda _a, b=bad: b)

    def test_interrupted_publish_missing_manifest_never_allows_older_run_downgrade(self):
        # Case 1 (exact reviewer repro): unversioned exe + sig present, manifest missing, no durable state -> FAIL CLOSED.
        partial_legacy = {"WinRust-x64.exe", "dev-manifest-x64.sig"}
        with self.assertRaises(RuntimeError):
            dp.decide_arch_action("x64", 99, 499, True, partial_legacy, {}, lambda _: None)
        with self.assertRaises(RuntimeError):
            dp.decide_arch_action("x64", 101, 501, True, partial_legacy, {}, lambda _: None)

        # Case 2: versioned binary from run 100/500 uploaded, crash before manifest -> older run 99/499 skipped, same run 100/500 repairs, newer 101/501 publishes.
        partial_versioned = {"WinRust-x64-run100-500.exe", "dev-manifest-x64.sig"}
        self.assertEqual(dp.decide_arch_action("x64", 99, 499, True, partial_versioned, {}, lambda _: None), "skip")
        self.assertEqual(dp.decide_arch_action("x64", 100, 499, True, partial_versioned, {}, lambda _: None), "skip")
        self.assertEqual(dp.decide_arch_action("x64", 100, 500, True, partial_versioned, {}, lambda _: None), "publish")
        self.assertEqual(dp.decide_arch_action("x64", 101, 501, True, partial_versioned, {}, lambda _: None), "publish")

        # Case 3: durable body highwater recorded 100/500, crash even before uploading any asset -> older run 99/499 skipped!
        self.assertEqual(dp.decide_arch_action("x64", 99, 499, True, set(), {"x64": (100, 500)}, lambda _: None), "skip")
        self.assertEqual(dp.decide_arch_action("x64", 100, 500, True, set(), {"x64": (100, 500)}, lambda _: None), "publish")
        self.assertEqual(dp.decide_arch_action("x64", 101, 501, True, set(), {"x64": (100, 500)}, lambda _: None), "publish")

    def test_decide_arch_enforces_monotonicity_fail_closed_and_same_run_repair(self):
        old_m = "winrust-dev-manifest 1\nchannel dev\nversion v0.9.0\ncommit " + "a" * 40 + "\nrun_id 500\nrun_number 100\narch x64\n"
        full = {"WinRust-x64-run100-500.exe", "dev-manifest-x64.txt", "dev-manifest-x64.sig"}
        st = {"x64": (100, 500)}

        self.assertEqual(dp.decide_arch_action("x64", 10, 1, False, set(), {}, lambda _: None), "publish")
        self.assertEqual(dp.decide_arch_action("arm64", 10, 1, True, full, st, lambda _: None), "publish")
        self.assertEqual(dp.decide_arch_action("x64", 99, 999, True, full, st, lambda _: old_m), "skip")
        self.assertEqual(dp.decide_arch_action("x64", 100, 500, True, full, st, lambda _: old_m), "skip")
        self.assertEqual(dp.decide_arch_action("x64", 100, 501, True, full, st, lambda _: old_m), "publish")

        missing_sig = {"WinRust-x64-run100-500.exe", "dev-manifest-x64.txt"}
        self.assertEqual(dp.decide_arch_action("x64", 100, 500, True, missing_sig, st, lambda _: old_m), "publish")

        with self.assertRaises(RuntimeError):
            dp.decide_arch_action("x64", 101, 600, True, full, st, lambda _: None)
        with self.assertRaises(ValueError):
            dp.decide_arch_action("x64", 101, 600, True, full, st, lambda _: "corrupt")

    def test_execute_publish_records_state_first_uploads_in_order_and_prunes_old(self):
        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            for name in ("WinRust-x64-run102-602.exe", "dev-manifest-x64.sig", "dev-manifest-x64.txt"):
                (d / name).write_bytes(b"ok")
            calls = []
            prev_notes = dp.format_release_notes("a" * 40, 101, {"x64": (101, 601)})
            existing_json = json.dumps({
                "body": prev_notes,
                "assets": [
                    {"name": "WinRust-x64-run99-599.exe"},
                    {"name": "WinRust-x64-run100-600.exe"},
                    {"name": "WinRust-x64-run101-601.exe"},
                ],
            })

            def fake_gh(args):
                calls.append(args)
                if args[:2] == ["api", "-i"]:
                    return 0, f"HTTP/2.0 200 OK\r\n\r\n{existing_json}", ""
                return 0, "", ""

            def with_prune_failure(args):
                result = fake_gh(args)
                if args[:2] == ["release", "delete-asset"] and "run99-" in args[3]:
                    return 1, "", "could not remove asset"
                return result

            warnings = io.StringIO()
            with redirect_stderr(warnings):
                dp.execute_publish(d, ["x64"], "b" * 40, 102, 602, with_prune_failure)
            self.assertIn("WinRust-x64-run99-599.exe", warnings.getvalue())
            self.assertIn("could not remove asset", warnings.getvalue())
            # Order: api inspect -> release edit (durable highwater FIRST) -> upload exe -> upload sig -> upload txt -> prune oldest.
            self.assertEqual(calls[1][:3], ["release", "edit", "dev"])
            self.assertIn('"run_id":602,"run_number":102', " ".join(calls[1]))
            uploads = [Path(c[3]).name for c in calls if c[:2] == ["release", "upload"]]
            self.assertEqual(uploads, ["WinRust-x64-run102-602.exe", "dev-manifest-x64.sig", "dev-manifest-x64.txt"])
            pruned = [c[3] for c in calls if c[:2] == ["release", "delete-asset"]]
            self.assertEqual(pruned, ["WinRust-x64-run99-599.exe", "WinRust-x64-run100-600.exe"])

            # Refuses to publish older run even inside execute_publish.
            with self.assertRaises(RuntimeError):
                for name in ("WinRust-x64-run100-600.exe",):
                    (d / name).write_bytes(b"ok")
                dp.execute_publish(d, ["x64"], "b" * 40, 100, 600, fake_gh)

    def test_openssl_signer_matches_rfc8032_and_rejects_wrong_pubkey(self):
        self.assertEqual(
            ds.OPENSSL_CANDIDATES,
            (r"C:\Program Files\Git\mingw64\bin\openssl.exe", r"C:\Program Files\Git\usr\bin\openssl.exe"),
        )
        # Official RFC 8032 Section 7.1 Test Vector 2 (public standard test vector, never a production key).
        seed_hex = "4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb"
        expected_pub = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"
        expected_v2_sig = (
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
            "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
        )
        with tempfile.TemporaryDirectory() as td:
            d = Path(td)
            v2_m = d / "v2.bin"
            v2_s = d / "v2.sig"
            v2_m.write_bytes(b"\x72")
            ds.sign_manifests_with_openssl(seed_hex, expected_pub, [(v2_m, v2_s)])
            self.assertEqual(v2_s.read_text(encoding="utf-8").strip(), expected_v2_sig)

            m = d / "dev-manifest-x64.txt"
            s = d / "dev-manifest-x64.sig"
            m.write_text(
                "winrust-dev-manifest 1\nchannel dev\nversion v0.9.0\n"
                "commit 0123456789abcdef0123456789abcdef01234567\nrun_id 555\nrun_number 100\n"
                "arch x64\n" + ("a" * 64) + " WinRust-x64-run100-555.exe\n",
                encoding="utf-8",
                newline="\n",
            )
            ds.sign_manifests_with_openssl(seed_hex, expected_pub, [(m, s)])
            sig = s.read_text(encoding="utf-8").strip()
            self.assertEqual(len(sig), 128)
            self.assertTrue(all(c in "0123456789abcdef" for c in sig))

            with self.assertRaises(ValueError):
                ds.sign_manifests_with_openssl(seed_hex, "00" * 32, [(m, s)])
            with self.assertRaises(ValueError):
                ds.sign_manifests_with_openssl("bad", expected_pub, [(m, s)])


if __name__ == "__main__":
    unittest.main()
