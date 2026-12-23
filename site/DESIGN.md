# MetaClean website design

## Visual thesis
A measured media-inspection bench: the file is treated as evidence, metadata categories are legible, and destructive operations are clearly separated from inspection. The visual language is quiet, technical and human-readable rather than a generic SaaS dashboard.

## Chosen composition
- **Hero:** editorial text on the left, an explicitly illustrative metadata specimen on the right. It explains what the product will detect without pretending to show live scan output.
- **Detection:** asymmetrical explanatory list plus a format-coverage table. This supports comparisons better than a row of repeated feature cards.
- **Workflow:** ordered, full-width stages with honest implementation labels.
- **LAN:** a separate transfer sequence, clearly marked as planned until the native host is implemented.
- **Release:** a clear build-status section and a dedicated download page linking only to published release assets and their SHA-256 checksums.

## Colour tokens
The current site uses a restrained graphite / forest-sage identity. Keep the green accent subdued and reserve amber for review/progress and red for destructive or warning states.

- background #050708
- surface #0C1112
- raised surface #131A1A
- text #ECF2EF
- muted text #A2B0A9
- dim text #7C8B83
- border #293530
- accent #A8D8BB
- warning #E9C17C
- destructive #E68C8C
- light background #F2F5F3, white surface, ink #13201A, accent #246B45

Do not add glow, blurred orbs, gradient headings or stacked translucent panels.

## Typography and layout
Use the platform system sans-serif for body and a system monospace for short technical labels and metadata values. 4px spacing rhythm; 8/12/18px radii; comfortable text measures and large responsive headings. Numbers, versions and status identifiers use tabular numerals. Minimum interactive target is 44px (48px preferred).

## Interaction
Theme switch must expose pressed state. Every link and button gets focus-visible and active feedback. Use small spring-like transforms only on controls where tactile feedback helps. Reduced motion disables nonessential animation and smooth scrolling. No external fonts, analytics or UI dependencies.

## Content and release accuracy
AI-generation clues are reported from file metadata only, never inferred from pixels or visual appearance. C2PA removal is an explicit separate choice because it removes provenance data. Metadata cleaning does not claim to remove pixel-level watermarks or cloud-side records.

Native preview binaries are publicly available for Android, Windows x86-64, Linux x86-64 and Linux ARM64. The Android APK is temporarily debug-signed; explain the clean-reinstall/data-loss caveat rather than implying it has a stable personal signing identity. LAN transfer is an opt-in feature, off by default. Continue to label any platform flow that still needs physical-device testing—especially Android system Trash approval—as unverified until that testing is completed.
