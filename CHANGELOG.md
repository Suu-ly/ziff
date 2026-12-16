# Ziff changelog

## 1.2.0 — 2026-12-16

### Reviewing changes

- External reviews open at the reviewed commit and merge base so comments stay aligned. Branch pickers use the matching Git remote, preferring `origin` when it matches.
- Each verified branch tip appears once as **Latest**. Selecting it follows the branch on refresh. Earlier commits stay pinned, and unverified revisions keep their SHA.
- The source and target pickers share cached remote branch listings. If a remote goes offline, its last known branches remain visible with a warning.
- Review warnings stack in the lower-right corner. Hover to pause a warning or trigger it again to restart its timer.

### Reading and selecting text

- Drag a selection near the top or bottom edge to scroll in either diff layout, File view, Find, notes and documentation popovers. Move farther outside to scroll faster.
- Diffs automatically show gaps of five or fewer hidden lines. Expanding a gap, finding a match or opening a note also reveals the last five lines or fewer.

### Integrations

- Added a shared Rust library for optional review integrations. Separate profiles keep settings, shortcuts and imported discussions isolated across launchers.

## 1.1.0 — 2026-12-15

- Added remote branch discovery, preview tabs in File view and word, line and whole-file selection in code.

## 1.0.0 — 2026-12-14

- Released the macOS app with branch and commit comparisons, side-by-side and unified diffs, File view, review notes and image previews.
