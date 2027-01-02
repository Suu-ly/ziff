# Ziff changelog

## 3.3.0 — 2027-01-02

- Choose the same branch on both sides to compare a commit with its first parent automatically. Select **Uncommitted changes** to see local edits against the branch tip, or pin the target to compare two commits directly.
- Ziff remembers groups separately for each branch comparison, pinned or automatic diff, and merge request. Groups for local edits start fresh when the underlying commit changes.
- Right-click a file or group tab to close it, close the others or close all tabs in that view. Closing groups requires confirmation.
- The commit picker shows the author, age, short SHA and line counts. Use the arrow keys to see the full title and exact commit time without changing the comparison.

## 3.2.1 — 2026-12-31

- Interface and code font samples now have a **Preview** label that matches the color pickers.
- Settings menus use the available space more efficiently and keep the selected font visible in short windows and at high zoom.

## 3.2.0 — 2026-12-31

- Reopen the last comparison, selected group and file tabs for each checkout, including merge requests in integrated builds. Run `ziff compare` to resume or `ziff compare --source HEAD` to start fresh.
- Resume remote comparisons from local commits. When a branch set to **Latest** has changed, choose **Update** to fetch and refresh.
- Command-click a symbol on either side of a diff to go to its definition. Select a symbol or part of its name to highlight its declaration and uses in the same file.
- In **Settings → Editor & appearance**, preview interface and code fonts with the mouse or arrow keys. Ziff lists installed editors and remembers your preference if an editor becomes temporarily unavailable.
- Open the source line for a note in your editor directly from the Notes panel.
- Toasts with a button below the message now leave 12 px above the button at 100% zoom.

## 3.1.0 — 2026-12-30

- Command-click a symbol on the source side of a diff to jump to its definition in place when it’s in the same file. Ziff reveals hidden context and keeps earlier reveals open.
- Click a line to see its author and date. Hover over the author for the commit message and click the short SHA to copy the full hash.
- Files that were only moved or renamed start collapsed. Expand one to read the whole file in a single column. Hidden lines at the end of a diff now have consistent padding.
- Open a file in your editor from either side of a diff. Ziff follows renames, finds the nearest surviving line for deletions and asks before opening a local copy that differs from a pinned revision.
- Enable **Cycle tabs in recently viewed order** to return to the last file or group with Control-Tab. Selecting a resolved note reveals its original location without reopening it.
- Branch pickers share remote listings for five minutes. When you change one side, Ziff can reuse the other side’s verified remote tip for up to an hour. **Refresh** fetches all remote branches set to **Latest**.
- Hover tooltips wrap long labels to fit the window and appear immediately when you move between nearby controls.

## 3.0.2 — 2026-12-28

- Selecting a branch, choosing **Latest** or refreshing now fetches both remote sides set to **Latest**. Ziff respects Git fetch mappings, preserves pinned revisions and keeps the previous comparison open if verification fails.
- Slow branch and commit changes show progress. Choose **Cancel** to stop loading and keep your current comparison.
- When you omit `--target`, `ziff compare` now fetches the latest remote default branch unless you pin its revision.
- External reviews fetch missing commits together. Git fetch has up to five minutes including retries, separate from the 15-second API timeout.

## 3.0.1 — 2026-12-27

- The selected tab now slides between Diff and File while the labels and icons stay in place.
- The sidebar and Collapse All icons animate as their controls change state. The line-count info icon uses your accent color while the breakdown is open.
- Docked Notes and Settings panels now open in place, while floating panels slide in from the edge. You can scroll the panel as it opens.

## 3.0.0 — 2026-12-27

- Click the additions and deletions in the header to compare file and line counts across the whole review, the filtered results and the active group.
- Ziff starts installed language servers earlier, including in file previews. If a ⌘-click takes longer than 150 ms, you can follow the definition lookup in the lower-left corner or press Escape to cancel it.
- In narrow windows, the sidebar moves out of the way when it would cover Find or an inline note draft. Your text and focus stay in place. Press ⌘F to bring Find back into view when Settings or Notes covers it.
- When an action repeats the same message, the notification flashes in place and restarts its timer if it has one. Background updates never trigger a flash. You can turn off flashes in **Settings → Animations → Floating panels**.
- Preview background colors on a sample file tree and syntax-highlighted code in Settings. The macOS window buttons now follow the top row when the window resizes.
- Integration authors should pass the current palette as the second argument to `integration::button_frame(id, palette)` when upgrading to 3.0.

## 2.0.2 — 2026-12-25

- Choose **Add note** in a diff header to comment on the whole file. You can save multiple notes above the first line. Switching between SVG preview and source keeps your draft.
- Right-click a diff header, its code or its sidebar entry and choose **Reveal all lines** to expand every hidden section in that file.
- The Notes panel now centers the selected note in the diff, even when several notes share the same lines or you switch review groups. Editing scrolls only as needed to keep the field and actions visible at high zoom.

## 2.0.1 — 2026-12-25

- The Notes badge now fits the count using your chosen font and zoom level. Single digits stay circular, and longer counts expand without changing height.
- Fixed a faint colored fringe around the Notes badge and the Settings notification dot in light and dark themes.

## 2.0.0 — 2026-12-25

- Ziff imports your saved reviews into SQLite on first launch and leaves the original `review.json` untouched. Preferences are stored separately. Ziff can restore reviews from its latest verified snapshot if the database becomes unreadable.
- Reviewed-file checkmarks expire after 60 days of inactivity. Imported checkmarks start with a full 60 days. Inactivity alone never removes notes or groups. After two checks confirm that a branch is gone, Ziff can remove review data specific to that branch. Open, pinned and merge request reviews are protected.
- Large files show code before highlighting finishes. Ziff colors visible lines first and reuses highlighting when you switch between Diff and File.
- Embedded code gets its own syntax colors, including TSX in Markdown and CSS inside TSX. Try Monokai Light in Settings.
- Hover over a warning to keep it on screen while you read it.

## 1.5.2 — 2026-12-24

- Preview accent and background colors in Settings. Pick a hue, adjust lightness and saturation, and press Enter to save or Escape to cancel. Ziff remembers each custom color when you switch back to the code theme.
- Use the arrow keys to browse the file tree and press Enter to open a file. In File view, Shift+Enter keeps it open in a permanent tab.
- Use Left and Right to switch between focused file or review group tabs. Settings and review controls scroll into view as you tab through them.

## 1.5.1 — 2026-12-24

- If you replaced only `/Applications/Ziff.app`, Ziff offers to update the original system launcher once. Choose **Update CLI** and approve the macOS administrator prompt, or return to Settings later. The package already installs both files.
- Settings hides **Update CLI** as soon as the launcher is current, including when another user updated it.
- The CLI reports the version of the installed edition. Integrations can start the viewer directly with their own launch arguments.

## 1.5.0 — 2026-12-24

- Both commit pickers now show added and removed lines next to **Uncommitted changes**. The counts compare each checkout with its own HEAD and refresh when you reopen the picker.
- Split a merge request or branch comparison into review groups from the Diff context menu. Switch groups with the same shortcuts as File tabs. Ziff saves groups locally and keeps the sidebar, Find and Quick Open focused on the active group.
- Agents can inspect assignments with `ziff group list` and create groups or move files in a single update with `ziff group apply`.
- `ziff --help` walks through a complete review. Use `ziff help note add` or `ziff note add --help` for individual commands, `ziff actions --json` for examples and response schemas, and `ziff --version` to check the installed edition.
- Floating windows share the dialog background. Context menus and submenus keep their menu shade. Both use layered shadows in light and dark modes.
- **Background color → Follow code theme** now uses the theme’s sidebar color for the window and file tree. Ayu Dark, Mirage and Light also use the editor backgrounds from the standard Ayu themes for VS Code.
- Background swatches now tint the editor and sidebar equally. File headers and hidden lines keep their previous contrast against the editor.
- Diff and File tabs now share the same hover strength as buttons. A thin outline marks the active tab. Unselected rows lighten on hover in dark mode and darken in light mode.
- Settings and Review Notes use a subtler background shade. Branch and commit pickers and Quick Open fade in without a dark flash.
- Light themes keep your chosen accent on solid buttons, switches and badges. Labels and icons use separate colors for readability.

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
