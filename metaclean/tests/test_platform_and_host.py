import json
import os
import sys
import tempfile
import time
import unittest
from unittest import mock
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.dirname(__file__)))
import app as metaclean


def make_jpeg_with_fbmd(record=b"FBMD01000012345678"):
    iptc = b"\x1c\x02\x28" + len(record).to_bytes(2, "big") + record
    irb = (
        b"8BIM" + (0x0404).to_bytes(2, "big")
        + b"\x00\x00" + len(iptc).to_bytes(4, "big") + iptc
    )
    if len(iptc) % 2:
        irb += b"\x00"
    payload = b"Photoshop 3.0\x00" + irb
    segment = b"\xff\xed" + (len(payload) + 2).to_bytes(2, "big") + payload
    return b"\xff\xd8" + segment + b"\xff\xd9"


class PlatformAndHostTests(unittest.TestCase):
    def setUp(self):
        self.client = metaclean.app.test_client()
        self.previous_host = dict(metaclean.HOSTING)

    def tearDown(self):
        with metaclean.HOSTING_LOCK:
            metaclean.HOSTING.update(self.previous_host)

    def test_dashboard_is_local_only_even_when_hosting_is_enabled(self):
        with metaclean.HOSTING_LOCK:
            metaclean.HOSTING.update(enabled=True, token="test-secret")
        response = self.client.get(
            "/",
            base_url="http://192.168.1.20:5000",
            environ_overrides={"REMOTE_ADDR": "192.168.1.30"},
        )
        self.assertEqual(response.status_code, 403)

    def test_private_lan_portal_requires_valid_share_token(self):
        with metaclean.HOSTING_LOCK:
            metaclean.HOSTING.update(enabled=True, token="test-secret")
        denied = self.client.get(
            "/remote?access=wrong",
            base_url="http://192.168.1.20:5000",
            environ_overrides={"REMOTE_ADDR": "192.168.1.30"},
        )
        self.assertEqual(denied.status_code, 403)
        allowed = self.client.get(
            "/remote?access=test-secret",
            base_url="http://192.168.1.20:5000",
            environ_overrides={"REMOTE_ADDR": "192.168.1.30"},
        )
        self.assertEqual(allowed.status_code, 200)
        self.assertIn(b"Send files to this device.", allowed.data)

    def test_public_client_cannot_use_host_portal(self):
        with metaclean.HOSTING_LOCK:
            metaclean.HOSTING.update(enabled=True, token="test-secret")
        response = self.client.get(
            "/remote?access=test-secret",
            base_url="http://192.168.1.20:5000",
            environ_overrides={"REMOTE_ADDR": "8.8.8.8"},
        )
        self.assertEqual(response.status_code, 403)

    def test_remote_upload_rejects_cross_origin_browser_post(self):
        with metaclean.HOSTING_LOCK:
            metaclean.HOSTING.update(enabled=True, token="test-secret")
        response = self.client.post(
            "/remote/clean?access=test-secret",
            data={},
            content_type="multipart/form-data",
            base_url="http://192.168.1.20:5000",
            environ_overrides={"REMOTE_ADDR": "192.168.1.30"},
            headers={
                "Origin": "https://attacker.example",
                "Sec-Fetch-Site": "cross-site",
            },
        )
        self.assertEqual(response.status_code, 403)
        self.assertEqual(response.get_json()["error"], "cross_origin_upload")

    def test_remote_upload_accepts_same_origin_portal_post(self):
        with metaclean.HOSTING_LOCK:
            metaclean.HOSTING.update(enabled=True, token="test-secret")
        response = self.client.post(
            "/remote/clean?access=test-secret",
            data={},
            content_type="multipart/form-data",
            base_url="http://192.168.1.20:5000",
            environ_overrides={"REMOTE_ADDR": "192.168.1.30"},
            headers={
                "Origin": "http://192.168.1.20:5000",
                "Sec-Fetch-Site": "same-origin",
            },
        )
        # Same-origin requests pass the origin guard and reach the upload
        # handler, which then rejects the intentionally empty file selection.
        self.assertEqual(response.status_code, 400)
        self.assertEqual(response.get_json()["error"], "no_uploads")

    def test_server_listener_is_available_on_all_network_interfaces(self):
        self.assertEqual(metaclean.BIND_HOST, "0.0.0.0")

    def test_host_status_builds_share_link_for_detected_lan_ip(self):
        with metaclean.HOSTING_LOCK:
            metaclean.HOSTING.update(enabled=True, token="lan-secret")
        with mock.patch.object(metaclean, "lan_ipv4_addresses", return_value=["192.168.1.44"]):
            status = metaclean.host_status()
        self.assertEqual(
            status["urls"],
            ["http://192.168.1.44:5000/remote?access=lan-secret"],
        )

    def test_termux_host_toggle_requests_and_releases_android_wake_lock(self):
        previous = metaclean.IS_TERMUX
        try:
            metaclean.IS_TERMUX = True
            with mock.patch.object(
                metaclean, "set_termux_wake_lock",
                side_effect=[
                    {"ok": True, "message": "Android wake lock active."},
                    {"ok": True, "message": "Android wake lock released."},
                ],
            ) as wake_lock:
                headers = {"X-MC-Token": metaclean.TOKEN}
                started = self.client.post(
                    "/api/host", json={"enabled": True}, headers=headers
                )
                self.assertEqual(started.status_code, 200)
                self.assertTrue(started.get_json()["host"]["enabled"])
                self.assertTrue(started.get_json()["host"]["wake_lock"]["ok"])

                stopped = self.client.post(
                    "/api/host", json={"enabled": False}, headers=headers
                )
                self.assertEqual(stopped.status_code, 200)
                self.assertFalse(stopped.get_json()["host"]["enabled"])
                self.assertEqual(wake_lock.call_args_list, [mock.call(True), mock.call(False)])
        finally:
            metaclean.IS_TERMUX = previous

    def test_duplicate_scan_uses_exact_content_not_names(self):
        with tempfile.TemporaryDirectory() as folder:
            samples = {
                "first.bin": b"same contents",
                "renamed-copy.dat": b"same contents",
                "same-size-different.bin": b"diff contents",
            }
            for name, data in samples.items():
                with open(os.path.join(folder, name), "wb") as handle:
                    handle.write(data)
            job = metaclean.new_job("duplicate-scan")
            try:
                with mock.patch.object(metaclean, "ROOT", folder):
                    metaclean.run_duplicate_scan_job(job, True, False)
                self.assertEqual(job["status"], "done")
                self.assertEqual(job["duplicate_groups"], 1)
                self.assertEqual(job["duplicate_files"], 2)
                with metaclean.DUPLICATE_REPORTS_LOCK:
                    report = metaclean.DUPLICATE_REPORTS[job["id"]]
                self.assertEqual(
                    {item["name"] for item in report[0]["files"]},
                    {"first.bin", "renamed-copy.dat"},
                )
            finally:
                with metaclean.DUPLICATE_REPORTS_LOCK:
                    metaclean.DUPLICATE_REPORTS.pop(job["id"], None)

    def test_duplicate_scan_does_not_count_hard_links_as_extra_data(self):
        if not hasattr(os, "link"):
            self.skipTest("Hard links are not supported on this platform.")
        with tempfile.TemporaryDirectory() as folder:
            first = os.path.join(folder, "first.bin")
            second = os.path.join(folder, "second.bin")
            with open(first, "wb") as handle:
                handle.write(b"one physical file")
            try:
                os.link(first, second)
            except OSError as exc:
                self.skipTest(f"Hard links are unavailable in this environment: {exc}")
            job = metaclean.new_job("duplicate-scan")
            try:
                with mock.patch.object(metaclean, "ROOT", folder):
                    metaclean.run_duplicate_scan_job(job, True, False)
                self.assertEqual(job["duplicate_groups"], 0)
            finally:
                with metaclean.DUPLICATE_REPORTS_LOCK:
                    metaclean.DUPLICATE_REPORTS.pop(job["id"], None)

    def test_duplicate_removal_keeps_selected_copy(self):
        with tempfile.TemporaryDirectory() as folder:
            keep_path = os.path.join(folder, "keep.bin")
            duplicate_path = os.path.join(folder, "duplicate.bin")
            content = b"identical duplicate payload"
            for path in (keep_path, duplicate_path):
                with open(path, "wb") as handle:
                    handle.write(content)
            digest = metaclean.sha256_file(keep_path)
            report = [{
                "hash": digest,
                "size": len(content),
                "files": [
                    {"rel": "keep.bin", "name": "keep.bin", "size": len(content), "mtime": 1},
                    {"rel": "duplicate.bin", "name": "duplicate.bin", "size": len(content), "mtime": 2},
                ],
                "copies": 2,
                "wasted_bytes": len(content),
            }]
            job = metaclean.new_job("duplicate-delete", 1)
            with mock.patch.object(metaclean, "ROOT", folder), \
                 mock.patch.object(metaclean, "ROOT_REAL", os.path.realpath(folder)):
                metaclean.run_duplicate_delete_job(
                    job, [{"hash": digest, "keep": "keep.bin"}], report
                )
            self.assertEqual(job["status"], "done")
            self.assertTrue(os.path.exists(keep_path))
            self.assertFalse(os.path.exists(duplicate_path))
            self.assertEqual(job["done"], 1)

    def test_duplicate_removal_refuses_changed_copy(self):
        with tempfile.TemporaryDirectory() as folder:
            keep_path = os.path.join(folder, "keep.bin")
            changed_path = os.path.join(folder, "changed.bin")
            content = b"same-size original"
            with open(keep_path, "wb") as handle:
                handle.write(content)
            with open(changed_path, "wb") as handle:
                handle.write(content)
            digest = metaclean.sha256_file(keep_path)
            with open(changed_path, "wb") as handle:
                handle.write(b"modified content!!")
            report = [{
                "hash": digest,
                "size": len(content),
                "files": [
                    {"rel": "keep.bin", "name": "keep.bin", "size": len(content), "mtime": 1},
                    {"rel": "changed.bin", "name": "changed.bin", "size": len(content), "mtime": 2},
                ],
                "copies": 2,
                "wasted_bytes": len(content),
            }]
            job = metaclean.new_job("duplicate-delete", 1)
            with mock.patch.object(metaclean, "ROOT", folder), \
                 mock.patch.object(metaclean, "ROOT_REAL", os.path.realpath(folder)):
                metaclean.run_duplicate_delete_job(
                    job, [{"hash": digest, "keep": "keep.bin"}], report
                )
            self.assertTrue(os.path.exists(keep_path))
            self.assertTrue(os.path.exists(changed_path))
            self.assertEqual(job["failed"], 1)

    def test_duplicate_removal_requires_explicit_confirmation(self):
        response = self.client.post(
            "/api/duplicates/not-a-real-report/remove",
            json={"confirm": False, "keepers": []},
            headers={"X-MC-Token": metaclean.TOKEN},
        )
        self.assertEqual(response.status_code, 400)

    def test_social_platform_metadata_is_classified_from_app_fields_and_package_ids(self):
        samples = [
            ("XMP", "CreatorTool", "Instagram 321.0", "social"),
            ("XMP", "Software", "com.whatsapp", "social"),
            ("XMP", "VendorApplication", "org.telegram.messenger", "social"),
            ("QuickTime", "Encoder", "com.twitter.android", "social"),
            ("XMP", "AppName", "TikTok 40.0", "social"),
        ]
        for group, name, value, expected in samples:
            with self.subTest(name=name, value=value):
                self.assertEqual(metaclean.classify(group, name, value), expected)

    def test_platform_names_in_captions_are_not_treated_as_app_metadata(self):
        self.assertEqual(
            metaclean.classify("Comment", "Comment", "I posted this on Instagram and X."),
            "other",
        )
        self.assertNotEqual(metaclean.classify("XMP", "Software", "X"), "social")

    def test_fbmd_is_classified_as_social_platform_metadata(self):
        self.assertEqual(
            metaclean.classify("IPTC", "Special Instructions", "FBMD01000012345678"),
            "social",
        )

    def test_fbmd_parser_finds_record_only_inside_jpeg_photoshop_iptc(self):
        jpeg = make_jpeg_with_fbmd()
        ranges = metaclean.find_fbmd_ranges_in_jpeg(jpeg)
        self.assertEqual(len(ranges), 1)
        start, end = ranges[0]
        self.assertEqual(jpeg[start:end], b"FBMD01000012345678")

    def test_fbmd_parser_ignores_malformed_or_unrelated_occurrences(self):
        jpeg = make_jpeg_with_fbmd(b"FBMD01G00012345678")
        self.assertEqual(metaclean.find_fbmd_ranges_in_jpeg(jpeg), [])
        unrelated = b"\xff\xd8FBMD01000012345678\xff\xd9"
        self.assertEqual(metaclean.find_fbmd_ranges_in_jpeg(unrelated), [])

    def test_fbmd_cleaning_preserves_jpeg_length_and_unrelated_bytes(self):
        with tempfile.TemporaryDirectory() as folder:
            source = os.path.join(folder, "photo.jpg")
            with open(source, "wb") as handle:
                handle.write(make_jpeg_with_fbmd())
            before = open(source, "rb").read()
            start, end = metaclean.find_fbmd_ranges_in_jpeg(before)[0]
            notes = []
            output = metaclean.step_fbmd(source, folder, ".jpg", "image", 0, notes)
            after = open(output, "rb").read()
            self.assertEqual(len(before), len(after))
            self.assertEqual(after[:start], before[:start])
            self.assertEqual(after[end:], before[end:])
            self.assertEqual(after[start:end], b"\x00" * (end - start))
            self.assertEqual(metaclean.find_fbmd_ranges_in_jpeg(after), [])
            self.assertTrue(any("Meta FBMD" in note for note in notes))

    def test_fbmd_original_scrub_preserves_source_photo_and_cleans_marker(self):
        with tempfile.TemporaryDirectory() as folder:
            source = os.path.join(folder, "photo.jpg")
            with open(source, "wb") as handle:
                handle.write(make_jpeg_with_fbmd())
            before = open(source, "rb").read()
            start, end = metaclean.find_fbmd_ranges_in_jpeg(before)[0]
            count = metaclean.remove_fbmd_from_file_in_place(source)
            after = open(source, "rb").read()
            self.assertEqual(count, 1)
            self.assertEqual(len(before), len(after))
            self.assertEqual(after[:start], before[:start])
            self.assertEqual(after[end:], before[end:])
            self.assertEqual(after[start:end], b"\x00" * (end - start))
            self.assertEqual(metaclean.find_fbmd_ranges_in_jpeg(after), [])

    def test_copy_cleanup_removes_fbmd_from_cleaned_copy_and_original(self):
        with tempfile.TemporaryDirectory() as folder:
            source = os.path.join(folder, "photo.jpg")
            with open(source, "wb") as handle:
                handle.write(make_jpeg_with_fbmd())
            fake_tools = {"exiftool": {"available": False}}
            with mock.patch.object(metaclean, "ROOT", folder), \
                 mock.patch.object(metaclean, "ROOT_REAL", os.path.realpath(folder)), \
                 mock.patch.object(metaclean, "WORK_BASE", folder), \
                 mock.patch.object(metaclean, "tools", return_value=fake_tools), \
                 mock.patch.object(metaclean, "plan_for", return_value=["fbmd"]), \
                 mock.patch.object(metaclean, "check_plan"), \
                 mock.patch.object(metaclean, "verify", return_value=None), \
                 mock.patch.object(metaclean, "index_upsert"):
                result = metaclean.clean_one("photo.jpg", "copy", "auto", fake_tools)
            original = open(source, "rb").read()
            cleaned = open(os.path.join(folder, "photo.cleaned.jpg"), "rb").read()
            self.assertEqual(result["status"], "ok")
            self.assertEqual(result["fbmd_removed_from_original"], 1)
            self.assertEqual(metaclean.find_fbmd_ranges_in_jpeg(original), [])
            self.assertEqual(metaclean.find_fbmd_ranges_in_jpeg(cleaned), [])

    def test_termux_disables_mat2_and_uses_native_fallback_plan(self):
        old_termux = metaclean.IS_TERMUX
        old_cache = dict(metaclean._TOOLS)
        try:
            metaclean.IS_TERMUX = True
            data = metaclean.tools(force=True)
            self.assertFalse(data["mat2"]["available"])
            self.assertIn("disabled on Termux", data["mat2"]["error"])
            fake = {
                "exiftool": {"available": True},
                "mat2": {"available": False},
                "ffmpeg": {"available": True},
                "qpdf": {"available": True},
            }
            self.assertEqual(metaclean.plan_for("image", ".jpg", "auto", fake), ["exiftool", "fbmd"])
            self.assertEqual(metaclean.plan_for("video", ".mp4", "auto", fake), ["ffmpeg", "exiftool"])
        finally:
            metaclean.IS_TERMUX = old_termux
            metaclean._TOOLS.clear()
            metaclean._TOOLS.update(old_cache)

    def test_delete_original_runs_only_after_cleaner_success(self):
        with tempfile.TemporaryDirectory() as folder:
            original = os.path.join(folder, "photo.jpg")
            output = os.path.join(folder, "photo.cleaned.jpg")
            with open(original, "wb") as handle:
                handle.write(b"source")
            job = metaclean.new_job("clean", 1)
            fake_result = {"rel": "photo.jpg", "status": "ok", "dest": output, "verified": True, "residual": [], "notes": []}
            with patch.object(metaclean, "tools", return_value={}), \
                 patch.object(metaclean, "clean_one", return_value=fake_result), \
                 patch.object(metaclean, "resolve", return_value=original), \
                 patch.object(metaclean, "media_scan"):
                metaclean.run_clean_job(job, ["photo.jpg"], "copy", "auto", False, True)
            self.assertFalse(os.path.exists(original))
            self.assertTrue(job["results"][0]["original_deleted"])

    def test_failed_clean_keeps_original(self):
        with tempfile.TemporaryDirectory() as folder:
            original = os.path.join(folder, "photo.jpg")
            with open(original, "wb") as handle:
                handle.write(b"source")
            job = metaclean.new_job("clean", 1)
            with patch.object(metaclean, "tools", return_value={}), \
                 patch.object(metaclean, "clean_one", side_effect=metaclean.ToolError("test failure")), \
                 patch.object(metaclean, "media_scan"):
                metaclean.run_clean_job(job, ["photo.jpg"], "copy", "auto", False, True)
            self.assertTrue(os.path.exists(original))
            self.assertFalse(job["results"][0].get("original_deleted", False))

    def test_run_all_passes_delete_original_preference(self):
        previous_items = metaclean.INDEX["items"]
        job = metaclean.new_job("run-all")
        scan = {"status": "done", "message": "", "id": "scan-test"}
        metaclean.INDEX["items"] = {
            "DCIM/photo.jpg": {
                "rel": "DCIM/photo.jpg", "supported": True, "cleaned": False
            }
        }
        try:
            with patch.object(metaclean, "new_job", return_value=scan), \
                 patch.object(metaclean, "run_scan_job", side_effect=lambda scan_job, hidden: scan_job.update(status="done")), \
                 patch.object(metaclean.os.path, "exists", return_value=False), \
                 patch.object(metaclean, "run_clean_job") as clean:
                metaclean.run_all_job(job, False, False, True, "copy")
            clean.assert_called_once_with(
                job, ["DCIM/photo.jpg"], "copy", "auto", False, True
            )
        finally:
            metaclean.INDEX["items"] = previous_items



    def test_recommended_sort_puts_supported_originals_first(self):
        previous = metaclean.INDEX["items"]
        items = [
            {"rel": "cleaned.cleaned.jpg", "name": "cleaned.cleaned.jpg", "type": "image", "supported": True, "cleaned": True, "twin": False, "size": 9000, "mtime": 30},
            {"rel": "unsupported.bin", "name": "unsupported.bin", "type": "other", "supported": False, "cleaned": False, "twin": False, "size": 99999, "mtime": 40},
            {"rel": "older.jpg", "name": "older.jpg", "type": "image", "supported": True, "cleaned": False, "twin": False, "size": 100, "mtime": 10},
            {"rel": "large.jpg", "name": "large.jpg", "type": "image", "supported": True, "cleaned": False, "twin": False, "size": 1000, "mtime": 20},
            {"rel": "has-copy.jpg", "name": "has-copy.jpg", "type": "image", "supported": True, "cleaned": False, "twin": True, "size": 50000, "mtime": 50},
        ]
        try:
            metaclean.INDEX["items"] = {item["rel"]: item for item in items}
            with patch.object(metaclean, "int_arg", side_effect=[0, 20]):
                with self.client.application.test_request_context("/api/files?type=all&sort=smart&order=asc"):
                    response = metaclean.api_files()
            data = response.get_json()
            self.assertEqual([item["rel"] for item in data["items"]], ["large.jpg", "older.jpg", "has-copy.jpg", "cleaned.cleaned.jpg"])
        finally:
            metaclean.INDEX["items"] = previous

    def test_native_duplicate_engine_is_required_without_python_fallback(self):
        job = metaclean.new_job("duplicate-scan")
        with patch.object(metaclean, "native_engine_path", return_value=None):
            with self.assertRaises(metaclean.ToolError):
                metaclean.run_native_duplicate_scan(job, True, False)

    def test_native_hashing_is_used_for_original_file_rechecks(self):
        payload = {"Hash": "ab" * 32}
        proc = mock.Mock(returncode=0, stdout=json.dumps(payload), stderr="")
        with patch.object(metaclean, "native_engine_path", return_value="/native/metaclean-fast"), \
             patch.object(metaclean.subprocess, "run", return_value=proc) as native_run:
            self.assertEqual(metaclean.sha256_file("/tmp/file.bin"), "ab" * 32)
        self.assertEqual(native_run.call_args.args[0], ["/native/metaclean-fast", "--hash", "/tmp/file.bin"])

    def test_duplicate_job_uses_native_visual_groups(self):
        group = {
            "hash": "visual:fixture", "size": 100, "copies": 2, "wasted_bytes": 50,
            "match_type": "visual", "similarity": 96,
            "files": [
                {"rel": "a.jpg", "name": "a.jpg", "size": 100, "mtime": 2, "sha256": "a" * 64, "fingerprint": "0" * 64},
                {"rel": "b.jpg", "name": "b.jpg", "size": 50, "mtime": 1, "sha256": "b" * 64, "fingerprint": "1" * 64},
            ],
        }
        job = metaclean.new_job("duplicate-scan")
        native = {"groups": [], "visual_groups": [group], "scanned": 2}
        with patch.object(metaclean, "run_native_duplicate_scan", return_value=native):
            metaclean.run_duplicate_scan_job(job, True, False, True)
        self.assertEqual(job["status"], "done")
        self.assertEqual(job["visual_groups"], 1)
        self.assertEqual(job["duplicate_groups"], 1)
        with metaclean.DUPLICATE_REPORTS_LOCK:
            metaclean.DUPLICATE_REPORTS.pop(job["id"], None)
    def test_visual_duplicate_delete_rechecks_file_hash_and_fingerprint(self):
        with tempfile.TemporaryDirectory() as folder:
            keep = os.path.join(folder, "keep.jpg")
            duplicate = os.path.join(folder, "similar.jpg")
            for path in (keep, duplicate):
                with open(path, "wb") as handle:
                    handle.write(b"fixture")
            digest = "ab" * 32
            fingerprint = "0" * 64
            group = {
                "hash": "visual:fixture", "size": 7, "match_type": "visual",
                "files": [
                    {"rel": "keep.jpg", "size": 7, "sha256": digest, "fingerprint": fingerprint},
                    {"rel": "similar.jpg", "size": 7, "sha256": digest, "fingerprint": fingerprint},
                ],
            }
            job = metaclean.new_job("duplicate-delete", 1)
            native_fingerprints = [
                {"Hash": digest, "Fingerprint": fingerprint},
                {"Hash": digest, "Fingerprint": fingerprint},
                {"Hash": "changed", "Fingerprint": fingerprint},
            ]
            with (
                patch.object(metaclean, "ROOT", folder),
                patch.object(metaclean, "ROOT_REAL", os.path.realpath(folder)),
                patch.object(metaclean, "native_file_hash", side_effect=native_fingerprints),
            ):
                metaclean.run_duplicate_delete_job(
                    job, [{"hash": "visual:fixture", "keep": "keep.jpg"}], [group]
                )
            self.assertTrue(os.path.exists(keep))
            self.assertTrue(os.path.exists(duplicate))
            self.assertEqual(job["failed"], 1)

if __name__ == "__main__":
    unittest.main()
