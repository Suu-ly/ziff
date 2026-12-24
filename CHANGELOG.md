# Ziff changelog

## Unreleased

- Split a merge request or branch comparison into review groups from the Diff context menu. Switch groups with the same shortcuts as File tabs. Ziff saves groups locally and keeps the sidebar, Find and Quick Open focused on the active group.
- Agents can inspect assignments with `ziff group list` and create groups or move files in a single update with `ziff group apply`.
- Floating menus and dialogs use layered shadows in both themes. In dark mode, lighter surfaces help them stand out from the workspace.

## 1.4.2 — 2026-12-21

- In **Settings → File tabs**, turn on **Cycle tabs in recently viewed order** to switch between recent files with **Ctrl+Tab**. The default still follows the tab bar.
- Ziff now installs missing language servers in the background the first time you view supported code. An eight-second notice lets you open Settings and shows when a quick install finishes. Reinstalls and updates remain manual in **Settings → Language servers**.
- Selected rows and accent buttons keep their highlight and use a slightly stronger tint on hover across pickers, Settings and the review workspace.
- The Whole Word button in Find now uses a letter spacing icon.
- Review integrations can show a descriptive label alongside the repository in the picker. Hover over a shortened choice to see the full text.

## 1.4.1 — 2026-12-18

- When no repository is open, Ziff now shows a blue folder with a Git branch badge. The prompt uses the same text size as the other empty states.

## 1.4.0 — 2026-12-17

### Review drafts

- Refresh keeps your draft visible and pauses editing while the diff loads. You can cancel the draft or resume editing if the refresh fails.
- Drafts follow moved lines and renamed files when Ziff can uniquely match the selection and its context. If the match is ambiguous, Ziff discards the draft and leaves the saved note intact.
- Changing filters keeps the file and whitespace changes you’re editing visible until you save or cancel. You can also edit notes on hidden files in the Notes panel.

### Mouse and keyboard

- A click started before a refresh, tab switch or menu update can no longer act on a different note, file or menu item.
- Fold controls and SVG preview toggles keep keyboard focus when the view updates.

## 1.3.0 — 2026-12-16

### Review notes

- Deleted notes now collapse with the same animation as resolved notes. Ziff saves the deletion immediately.

### File navigation

- Right-click a file in either sidebar or the blank area below a short file to open its context menu.
- Choose **Open in File View** in a diff to open a permanent tab at the corresponding source line.
- In File view, press **⌘⇧T** to reopen the last closed tab with its position, selection and scroll restored. Reopened tabs stay open alongside the current preview.

### Refresh and revision pickers

- Refresh keeps the file and code you were reading in view as branches advance. Both diff layouts, File view and external reviews support this behavior.
- The **Refresh** button now shows progress without a second message in the lower-left corner of Diff or File view.
- Branch and commit pickers highlight the current choice when opened and when you clear a search.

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
