# MetaClean design system

## Visual thesis

MetaClean should read like a compact media-inspection instrument: dark, quiet and exact. The interface gives the file and its findings priority, uses restrained mint only for verified state, and makes irreversible actions explicit.

## Product truth and scope

- The Android application is being rebuilt as a standalone native Rust app. No Termux, embedded web browser or external command-line tools belong in the final APK.
- The website is a static product and release-information surface. It must not imply that an APK is available until a signed, verified artifact is published.
- Metadata detection is evidence-based. Embedded software identifiers, prompts, model/workflow fields and Content Credentials are reported when present; image appearance alone is not proof of AI generation.
- C2PA/Content Credentials removal is a separate, opt-in operation. Pixel-level or steganographic watermark removal is not part of metadata cleaning.
- Source identity, media names and the user's local gallery must be protected by verified staging and an app-private receipt index.

## Color tokens

Dark is the default, with AMOLED black and graphite layers.

| Token | Dark | Light | Use |
|---|---|---|---|
| `--bg` | `#050708` | `#F2F5F3` | Page background |
| `--surface` | `#0C1112` | `#FFFFFF` | Main panels |
| `--surface-raised` | `#131A1A` | `#E8EFEB` | Raised surfaces |
| `--text` | `#ECF2EF` | `#13201A` | Primary text |
| `--muted` | `#A2B0A9` | `#4D6256` | Body supporting text |
| `--dim` | `#7C8B83` | `#607268` | Metadata labels |
| `--line` | `#293530` | `#CCD8D1` | Rules and borders |
| `--accent` | `#A8D8BB` | `#246B45` | Primary action and verified state |
| `--accent-ink` | `#102019` | `#FFFFFF` | Text on accent |
| `--warn` | `#E9C17C` | `#8B5C13` | Review and caution |
| `--danger` | `#E68C8C` | `#A62C2C` | Destructive state |

No gradients, neon, glowing outlines or decorative background orbs.

## Typography

- Display and body: native system sans-serif stack. No remote fonts.
- Technical values: `ui-monospace, SFMono-Regular, Consolas, monospace`.
- Display scale: 48/1.04 desktop hero, 38/1.08 mobile hero, 28/1.15 section heading, 18/1.35 subsection, 16/1.55 body, 13/1.5 supporting text.
- Use tabular numerals for changing counters and sizes.
- Keep measure between 55 and 75 characters for long-form copy.

## Spacing and geometry

- 4px base; use 4, 8, 12, 16, 24, 32, 48, 64, 88 and 112px.
- Radii: 8px compact controls, 12px panels, 18px feature surfaces, 999px only for tiny status labels.
- Border-first surfaces. Use one restrained shadow for overlays only.
- Minimum web touch target 44px; native Android touch target 48dp.
- Page maximum width 1160px with responsive side gutters.

## Composition rules

- Prefer asymmetric instrument layouts, evidence tables, timelines and carefully ruled sections over repeated feature-card grids.
- Keep the file / metadata evidence visual central. Never use a fake dashboard, synthetic metrics, fabricated testimonials or unlabelled mock data.
- Any illustrative metadata record must be labelled as illustrative.
- Use small uppercase technical labels only for actual states and section context, not as decoration.
- Keep navigation short: Product, Detection, Workflow, Download, Source.
- The website and native UI share the same dark graphite / silver / mint hierarchy.

## Motion

- Small control feedback: 120–180ms.
- Section and panel movement: 200–280ms.
- Use spring-like response only for meaningful spatial interaction; never call an ease curve a spring.
- No scroll-triggered entrance choreography, looping decorative animation or fake progress.
- Respect `prefers-reduced-motion`; state and progress remain clear without animation.

## Components

- Primary button: 48px minimum height, accent fill, dark text, 8px radius, clear focus ring.
- Secondary action: transparent fill, line border, same dimensions.
- Status: neutral by default; mint only for a verified result; amber for review; red only for destructive action.
- Evidence rows: label, value, source format and confidence are clearly separated. Unknown is not presented as absent.
- Destructive actions: summary first, clear cancel path, explicit action and an accurate hold indicator.
- Tables and code samples should wrap safely on narrow screens.

## Accessibility and quality

- WCAG AA contrast for ordinary text in dark and light theme.
- Keyboard focus-visible on every actionable element.
- Use semantic headings, links, buttons and status regions.
- Reduced motion, 200% zoom and narrow viewport operation are required.
- Avoid remote images, analytics, trackers, external font requests and nonessential cookies on the static site.
- A release or privacy claim must match a tested artifact and actual deployment state.

## Native mobile application surfaces

The Android UI shares this system through Slint. Keep the existing graphite / silver / restrained mint identity; use mint only for verified success, amber for review or unsupported states, and red only for destructive actions.

- **Navigation:** Gallery, Activity and Settings remain the primary destinations. Back navigation is separate from destination switching.
- **System geometry:** the Slint window owns the actual Android activity viewport. Apply runtime status-bar and navigation-bar insets; scroll content and bottom actions must remain outside gesture and three-button navigation areas. Never substitute a fixed device-height or hard-coded bottom offset for runtime insets.
- **Touch and text:** use at least 48dp hit areas, allow long filenames and status messages to wrap, and respect Android font scaling. Keep labels readable at compact phone widths.
- **Processing states:** distinguish Cleaned, Already clean, Unsupported and Failed. An unsupported container must read “Not cleaned — unsupported container”; never present it as success.
- **Review and deletion:** all duplicate matches remain review-only. Exact hash matches may be selected for reversible system Trash only after the keeper and extras are re-verified.
- **Accessibility:** provide visible pressed / selected states, accessible labels, clear focus, and a non-gesture path for every important action.

Implementation follows the product-specific mobile guidance in 0xb0rn3/web-design (AGENTS.md and skills/13-mobile-app-ui.md). Gallery shots are research references, not production specifications.
