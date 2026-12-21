#!/usr/bin/env python3
"""Regression tests for automatic MetaClean release download page updates."""
from __future__ import annotations

import importlib.util
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MODULE_PATH = ROOT / "scripts" / "update-download-page.py"
PAGE_PATH = ROOT / "site" / "download.html"

SPEC = importlib.util.spec_from_file_location("update_download_page", MODULE_PATH)
assert SPEC and SPEC.loader
UPDATER = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(UPDATER)


class DownloadPageReleaseTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.source = PAGE_PATH.read_text(encoding="utf-8")

    def assert_release_links(self, page: str, tag: str) -> None:
        urls = re.findall(
            r'href="(https://github\\.com/0xb0rn3/MetaClean/releases/download/[^"]+)"',
            page,
        )
        self.assertEqual(len(urls), 18, "all 18 binary/checksum links must remain")
        self.assertTrue(all(f"/releases/download/{tag}/" in url for url in urls))
        self.assertNotIn("preview3-candidate", page)
        self.assertNotIn("50844077922", page)
        self.assertNotIn("2531b378", page)

    def test_first_release_replaces_temporary_candidate_links(self) -> None:
        page = UPDATER.update_page(self.source, "v0.1.1-preview.3")
        self.assert_release_links(page, "v0.1.1-preview.3")
        self.assertIn("18 published assets", page)
        self.assertIn("Latest published release", page)

    def test_subsequent_release_updates_an_already_updated_page(self) -> None:
        first = UPDATER.update_page(self.source, "v0.1.1-preview.3")
        second = UPDATER.update_page(first, "v0.1.1-preview.4")
        self.assert_release_links(second, "v0.1.1-preview.4")
        self.assertNotIn("/releases/download/v0.1.1-preview.3/", second)

    def test_rejects_non_preview_tag(self) -> None:
        with self.assertRaises(ValueError):
            UPDATER.update_page(self.source, "latest")

    def test_preview_number_is_displayed_without_changing_asset_paths(self) -> None:
        page = UPDATER.update_page(self.source, "v0.1.1-preview.12")
        self.assertIn("Preview 12", page)
        self.assert_release_links(page, "v0.1.1-preview.12")


if __name__ == "__main__":
    unittest.main(verbosity=2)
