#!/usr/bin/env python3
"""Refresh the static download page after a verified GitHub prerelease is published."""
from __future__ import annotations

import argparse
import html
import re
from pathlib import Path


def update_page(source: str, tag: str, asset_count: int = 18) -> str:
    match = re.fullmatch(r"v(\\d+\\.\\d+\\.\\d+)-preview\\.(\\d+)", tag)
    if not match:
        raise ValueError(f"Unsupported preview release tag: {tag!r}")

    version = tag
    preview = f"Preview {int(match.group(2))}"
    safe_tag = html.escape(tag, quote=True)
    release_url = f"https://github.com/0xb0rn3/MetaClean/releases/tag/{safe_tag}"

    page = source
    page, removed = re.subn(
        r'    <section class="page-panel" id="preview3-candidate".*?</section>\\n\\n',
        "",
        page,
        count=1,
        flags=re.DOTALL,
    )
    if removed != 1:
        raise ValueError("Could not locate the temporary candidate-download section.")

    page = re.sub(
        r'<meta name="description" content="[^"]*">',
        f'<meta name="description" content="Download the latest verified MetaClean {version} prerelease for Android, Windows and Linux, with SHA-256 checksums.">',
        page,
        count=1,
    )
    page = re.sub(
        r'    <p class="eyebrow">.*?</p>',
        '    <p class="eyebrow"><span>NATIVE APPS</span><span class="eyebrow-rule"></span><span>LATEST VERIFIED RELEASE</span></p>',
        page,
        count=1,
        flags=re.DOTALL,
    )
    page = re.sub(
        r'    <p class="page-intro">.*?</p>',
        f'    <p class="page-intro">MetaClean {version} is the latest verified prerelease. The Android universal APK, Windows x86-64 build, Linux x86-64 packages and Linux ARM64 packages were built from this tagged source. Release assets and SHA-256 checksums are published together below.</p>',
        page,
        count=1,
        flags=re.DOTALL,
    )
    page = re.sub(
        r'    <div class="page-meta">.*?</div>',
        f'    <div class="page-meta"><span>Latest release: {version}</span><span>{asset_count} published assets</span><span>Local-first processing</span></div>',
        page,
        count=1,
        flags=re.DOTALL,
    )

    release_section = f'''    <section class="page-panel" id="release-status" aria-labelledby="release-status-title">
      <span class="download-state"><span class="state-dot" aria-hidden="true"></span> Latest published release · {preview}</span>
      <h2 id="release-status-title">{preview} · permanent release downloads</h2>
      <p>MetaClean {version} is the latest tagged GitHub prerelease and has {asset_count} published assets covering Android, Windows, Linux x86-64 and Linux ARM64, including SHA-256 checksum files. These are permanent release downloads, not temporary CI artifacts.</p>
      <p><a class="inline-link" href="{release_url}">Open MetaClean {version} release</a></p>
    </section>'''

    page, replaced = re.subn(
        r'    <section class="page-panel" id="release-status".*?</section>',
        release_section,
        page,
        count=1,
        flags=re.DOTALL,
    )
    if replaced != 1:
        raise ValueError("Could not locate the existing release-status section.")

    # Keep every platform download link and release link synchronized to this tag.
    page = re.sub(r'v\\d+\\.\\d+\\.\\d+-preview\\.\\d+', version, page)
    page = re.sub(r"Preview \\d+", preview, page)
    page = page.replace("latest formal release", "latest published release")
    page = page.replace("Latest formal release", "Latest published release")

    if "preview3-candidate" in page or "50844077922" in page or "2531b378" in page:
        raise ValueError("A temporary candidate build reference remains on the download page.")
    if f"/releases/download/{version}/" not in page:
        raise ValueError("The platform download links were not updated to the new tag.")
    return page


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", required=True, help="Published tag, e.g. v0.1.1-preview.3")
    parser.add_argument("--asset-count", type=int, default=18)
    parser.add_argument("--file", default="site/download.html")
    args = parser.parse_args()

    target = Path(args.file)
    original = target.read_text(encoding="utf-8")
    updated = update_page(original, args.tag, args.asset_count)
    if updated == original:
        print(f"Download page already points to {args.tag}; no change needed.")
        return 0
    target.write_text(updated, encoding="utf-8")
    print(f"Updated {target} to {args.tag} ({args.asset_count} release assets).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
