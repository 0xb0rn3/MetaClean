# MetaClean website design

## Visual thesis
An inspection bench for personal media. The site communicates care before change: precise type, evidence-led language, graphite surfaces and a clear media-provenance taxonomy.

## Direction
Three compositions considered:
1. **Inspection sheet:** chosen. A broad editorial title with a right-hand evidence sheet, then a format matrix and clear workflow.
2. **Gallery wall:** visually rich but unsuitable until real gallery screenshots exist.
3. **Developer console:** useful for engineering notes but too code-heavy for ordinary Android users.

## Tokens
Shared AMOLED graphite and silver palette:
- background #050608, raised #0C0F12, raised-2 #151A1F
- border #303940, primary #F1F4F5, secondary #B3BDC3, muted #87939A
- accent #D6E0E4, verified #8BC9A7, review #E6B66D, destructive #E58A8A
- light theme #F6F7F8, white surfaces, ink #11171B
Status colors are semantic only and are always paired with text.

## Type and layout
Native system sans-serif. Large product title, comfortable paragraph measure and tabular numbers for versions. 4px spacing rhythm, 48px controls, 10–16px radii. Hairline separators, no nested card stacks. Full-width content sections vary by purpose: product explanation, workflow rows, metadata taxonomy, coverage table and LAN flow.

## Interaction
Small press feedback and restrained spring-like tab/navigation movement where useful. Reduced-motion preference removes nonessential movement. Buttons and links need hover, focus-visible and active states. No mouse-only features. No external font or animation dependency.

## Honest content
Never imply the APK, gallery scanner, replacement transaction, AI metadata coverage or LAN portal is shipped until CI, artifact and device checks pass. Download remains unavailable until a signed APK, SHA-256 and release manifest are published.