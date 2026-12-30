#!/usr/bin/env python3
"""Guard MetaClean's public site against stale preview hosts and release copy."""
from __future__ import annotations

import re
import xml.etree.ElementTree as ET
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlparse

ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "site"
CANONICAL_HOST = "metaclean.oxborn3.com"
OBSOLETE_HOSTS = ("metaclean.pages.dev", "metaclean-29n.pages.dev")


class HeadMetadata(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.canonical: list[str] = []
        self.og_images: list[str] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        values = {key.lower(): (value or "") for key, value in attrs}
        if tag.lower() == "link" and values.get("rel", "").lower() == "canonical":
            self.canonical.append(values.get("href", ""))
        if tag.lower() == "meta" and values.get("property", "").lower() == "og:image":
            self.og_images.append(values.get("content", ""))


def require_canonical(url: str, label: str) -> None:
    parsed = urlparse(url)
    assert parsed.scheme == "https", f"{label} must use HTTPS: {url}"
    assert parsed.netloc == CANONICAL_HOST, f"{label} must use {CANONICAL_HOST}: {url}"


def main() -> None:
    pages = sorted(path for path in SITE.glob("*.html") if path.name != "404.html")
    assert pages, "no public HTML pages found"
    all_site_text = []
    for path in pages:
        source = path.read_text(encoding="utf-8")
        all_site_text.append(source)
        parser = HeadMetadata()
        parser.feed(source)
        assert len(parser.canonical) == 1, f"{path.name} must have exactly one canonical URL"
        require_canonical(parser.canonical[0], f"{path.name} canonical URL")
        assert parser.og_images, f"{path.name} must declare an Open Graph image"
        for image in parser.og_images:
            require_canonical(image, f"{path.name} Open Graph image")

    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    assert f"https://{CANONICAL_HOST}/download.html" in readme, "README must link to the canonical download page"
    for obsolete_host in OBSOLETE_HOSTS:
        assert obsolete_host not in readme, f"README still contains retired hostname: {obsolete_host}"

    release_workflow = (ROOT / ".github/workflows/android-native.yml").read_text(encoding="utf-8")
    assert '"https://metaclean.oxborn3.com/download.html"' in release_workflow, (
        "release workflow must rewrite download links to the canonical host"
    )
    assert '"https://metaclean.pages.dev/download.html",' not in release_workflow, (
        "release workflow must not generate links to the unowned Pages hostname"
    )

    combined = "\\n".join(all_site_text)
    for obsolete_host in OBSOLETE_HOSTS:
        assert obsolete_host not in combined, f"site HTML still contains retired hostname: {obsolete_host}"
    assert "v0.1.1-preview.4" not in (SITE / "terms.html").read_text(encoding="utf-8"), (
        "Terms must not hard-code an obsolete release version"
    )
    privacy = (SITE / "privacy.html").read_text(encoding="utf-8").lower()
    assert "planned local-first android app" not in privacy, "Privacy description must describe the current native apps"

    robots = (SITE / "robots.txt").read_text(encoding="utf-8")
    assert f"Sitemap: https://{CANONICAL_HOST}/sitemap.xml" in robots
    for obsolete_host in OBSOLETE_HOSTS:
        assert obsolete_host not in robots

    sitemap = ET.parse(SITE / "sitemap.xml").getroot()
    ns = {"s": "http://www.sitemaps.org/schemas/sitemap/0.9"}
    locations = [node.text or "" for node in sitemap.findall("s:url/s:loc", ns)]
    assert locations, "sitemap must include at least one page"
    assert len(locations) == len(set(locations)), "sitemap locations must be unique"
    for url in locations:
        require_canonical(url, "sitemap location")

    homepage = (SITE / "index.html").read_text(encoding="utf-8")
    assert "Video frame similarity review" in homepage, "homepage must describe the shipped video-frame review path"
    assert "five presentation-time frames" in homepage, "homepage must disclose the video frame sampling approach"

    print(f"MetaClean site configuration passed: {len(pages)} pages, {len(locations)} sitemap URLs.")


if __name__ == "__main__":
    main()
