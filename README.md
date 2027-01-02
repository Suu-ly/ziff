# Ziff

See the [changelog](CHANGELOG.md) for release notes and [Publishing a version](#publishing-a-version) for maintainer instructions.

A native macOS branch review app. Open `dist/Ziff.app` in Finder, then use the two split buttons in the title bar to choose the source and target. Each button opens branch search on the left and commit history on the right. Each picker highlights the current choice and scrolls it into view. Clearing the search returns to that choice. Local branches appear first, followed by remote-tracking branches. Each group is sorted by the committer date of its tip, newest first. The source and target pickers share remote branch listings in memory for five minutes. After that, opening either picker shows cached results while Ziff checks the remotes in the background. Use **Refresh** to force a check the next time you open a picker. Branches that have never been fetched appear alphabetically below the existing results. Selecting a remote branch or choosing **Latest** on it always fetches that branch. When you change the other side of the comparison, Ziff reuses a verified remote-tracking tip for up to one hour after fetching it. Switching branches does not restart the hour. **Refresh** fetches every remote branch set to **Latest** in the comparison. Switching repositories clears both caches. Ziff groups requests by remote and leaves your checkout unchanged. For existing tracking refs, Ziff follows the configured Git fetch mappings. If no mapping applies, it tries the same branch name on the remote. Conflicting mappings and explicit exclusions stop the fetch. If a required branch cannot be verified, Ziff keeps the previous comparison and shows an error. If a remote is offline, its last known branches stay visible with a warning. Ziff retries on the next picker opening after 30 seconds. Type to fuzzy-search the list. A cloud marks remote branches. Hover over a branch to read its full name.

## Review

### Reopening a workspace

Ziff remembers one workspace per checkout in each profile. Linked Git worktrees have separate workspaces. Opening Ziff from Finder returns to the last checkout. Opening a checkout restores its comparison, groups, selected group, Diff or File view, and ordered tabs, including the active tab and preview. Ziff skips files that are gone. It saves references and paths, then reads uncommitted changes from disk again when you reopen.

Saved comparisons open using local Git refs. Ziff checks remote branches set to **Latest** in the background. If a tip has changed, choose **Update** in the notification to fetch and refresh. Dismiss it to keep the current comparison. You can still use **Refresh** later. An offline check leaves the local diff open.

Builds with a review integration reopen merge requests through the provider, which may require signing in. If a comparison can’t reopen, use **Retry**, pick another comparison or choose another repository. The last saved workspace stays available until a replacement loads.

### Review groups

In **Diff**, right-click a changed file, its diff, or a folder and choose **Add to group → New group**. Type a name and press Enter. The first group adds tabs beside **Diff / File**. Select a tab to limit the sidebar, diff, Find and Quick Open to that group. Your filters still apply. The tab shortcuts below work in both views, with separate histories.

Each file belongs to one group. If you assign the last file while viewing **Unassigned**, Ziff switches to the destination group and keeps that file selected if it passes the filters. If an inline draft keeps a filtered file visible, this automatic switch discards the draft and hides the file. Other assignments keep you on the current tab. Adding a folder moves all its changed files, including filtered files and files from other groups. **Remove from group** returns files to **Unassigned**. On a folder, it affects only the active group, including its filtered files.

The **Unassigned** tab disappears when every file has a group and returns when a file becomes unassigned. Filters alone never hide the tab. Closing a named group asks for confirmation and returns its files to Unassigned. The tabs disappear when you close the last named group. Ziff remembers groups automatically in your local profile. **Close All** in Diff clears the groups for the current review.

- **Branch comparisons.** With both branches on **Latest**, your groups follow the same source and target in that checkout. If commits arrive while you’re away, returning works like **Refresh**. New paths appear in **Unassigned**.
- **Individual diffs.** With **Auto** or a pinned commit, each pair of displayed commits has its own groups within that checkout and branch pair. When **Latest → Auto** advances, the new commit starts fresh. Return to an earlier diff to recover its groups, even after a restart.
- **Uncommitted changes.** Groups follow your edits until the underlying commit changes. Committing even one file starts a fresh grouping on the next refresh or reopen. Amending or resetting to a different commit has the same effect.
- **Merge requests.** Each request has its own groups, which persist across updates and stay separate from branch comparisons.

Within the same review, if a path disappears from the diff and returns, it keeps its group until you move it, remove it from the group or close the group. This also applies after a restart or when a different file reuses the path. When Git identifies an unambiguous rename, the assignment moves to the new path.

### Review controls

Right-click or Control-click a tab in **Diff** or **File** to **Close** that tab, **Close Others** to keep it, or **Close All** in the current view. File view asks for confirmation when two or more tabs would close. In Diff, press **⌘W** to close the active named group. Diff always asks for confirmation before closing groups. **Unassigned** cannot be closed. Choosing **Close Others** on it closes all named groups.

Transient warnings stack in the lower-left corner. Each lasts eight seconds. Hover anywhere on a warning, including its padding, to pause the timer. Clicks anywhere on the card stay on the card. Repeating the same warning resets its timer in place.

- Press **⌘D** or use the **Diff / File** switcher to browse the selected source commit and return to the diff. Click a file in the File sidebar to preview it immediately. The preview tab has an *italic* filename. Previewing another file replaces that tab, even if a permanent tab is active. Double-click the file or its tab to keep it open. Shift-click and **⌘P** open permanent tabs. Selecting an open file reuses its tab. **⌘P** searches all tracked paths and **⌘F** searches the active file. Use **⌘W** to close the active tab. Press **⌘⇧T** to reopen the last tab you closed, including a preview. It returns as a permanent tab in its original position with its scroll position, selection and SVG mode restored. Any current preview stays open. Repeat to reopen up to 50 tabs from the same source revision. Closing the last tab leaves File view empty, including when it was a preview. Press **⌘W** with no tabs to return to Diff. **⌘D** preserves all tabs, including the preview. Both file trees center an automatically selected file only when it falls partly or completely outside the visible area. Line blame and the source worktree appear together in the lower-right corner in both views. Lines introduced by local edits show **Uncommitted changes**. Switching back restores the diff and any unfinished review note.

- **Ctrl+Tab** and **Ctrl+Shift+Tab** move forward and backward along the tab bar by default. With **Settings → Tabs → Cycle tabs in recently viewed order** enabled, **Ctrl+Tab** returns to the previous group in Diff view or the previous file in File view. Hold **Ctrl** and press **Tab** again to see older tabs immediately. Add **Shift** to reverse direction. Release **Ctrl** to finish switching. Two separate taps of **Ctrl+Tab** take you back to the tab you started on. **⇧⌘]** and **⇧⌘[** always follow the tab bar. **⌘1–8** selects a tab by position and **⌘9** selects the last tab.

- In either commit picker, **Uncommitted changes** appears above **Latest** for a local checkout. Ziff uses the open checkout if it matches the branch, or the only other checkout of that branch. If several other worktrees match, open the intended checkout in Ziff or run the command with `ziff -C <path>`. You can still compare commits from any checkout.
- Two bars pulse while Ziff calculates line counts for commits and uncommitted changes. When you reopen the picker, Ziff shows the last counts for that checkout and branch tip while checking for local changes in the background. These counts stay in memory only. A clean checkout shows **+0 −0**, including files with converted line endings or Git LFS. Ziff captures staged and unstaged edits, deletions and untracked files that Git does not ignore. Edited files show their final contents on disk, even when a Git clean filter changes what gets staged. **Refresh** takes a new snapshot. Ziff leaves your index, branches and Git objects untouched.
- To isolate local edits, select the same branch on both sides and choose **Uncommitted changes** on the source. **Auto** switches to **Latest** for the target. A manually pinned target stays fixed. With another branch on **Latest** as the target, the diff includes the branch’s changes since the common ancestor. A working target or a pinned commit on either side compares the two snapshots directly.
- Choose **Latest** to follow a branch on refresh. Choose any commit below it, including the newest one, to pin that exact commit across refreshes and restarts. Search commits by message, author or SHA. The default branch shows its full history. Other branches show commits that the default branch does not contain.
- Each commit shows its age, author and short SHA below the title, with additions and deletions on the right. Use **↑** or **↓** to see the full title, author and exact commit time without changing the comparison. The picker uses the committer’s date and time zone. Line blame uses the author’s date.
- Choosing the same branch on both sides defaults the target to **Auto**. The diff matches the source commit’s line counts. It compares against the first parent, even if that parent is absent from the picker. An initial commit shows all files as additions. If a shallow checkout lacks the parent, fetch more history. **Latest** with **Auto** follows the newest commit on refresh. Pin the source to keep reviewing a specific commit. Pin the target to compare two commits directly, then choose **Auto** to follow the source again. The picker dims and skips choices that would compare a commit with itself.
- Notes are shared across revisions of the same checkout and branch pair. For example, all commits in `topic → topic` share notes, while `topic → main` has its own notes. A line note appears as **Outdated** when Ziff cannot uniquely match its location.
- With different branches on **Latest**, the diff shows source changes since the common ancestor. Slow branch and commit changes show a progress toast. Choose **Cancel** to keep the current comparison. Refresh keeps your place in Diff and File views, including external reviews. When commits change, Ziff looks for the same code in the updated file and keeps collapsed files and expanded context where possible. If the file leaves the diff, Ziff moves to the next surviving file or the previous one. Selecting a file while the refresh loads takes priority.

- Click a symbol, double-click it, or drag to select all or part of its name to highlight its declaration and uses in the same file. In a split diff, highlights stay on the side you clicked. Shared lines in a unified diff use the source revision. Click whitespace to clear the highlights. If the language server cannot resolve references, Ziff silently clears the previous highlights.
- Hover over a symbol in TypeScript, JavaScript, Go, Rust, Swift, Python or Kotlin to see its type and documentation. Each side uses its reviewed commit. In File view or on either side of a diff, hold **⌘** to underline a symbol with a known definition. **⌘-click** it or right-click and choose **Go to Definition**. If there are several matches, choose a location from the list. Hover over a shortened path to see its full name.
- In Diff view, definitions in the same file open in place. A jump to a hidden definition shows up to 10 lines of context on each side and keeps earlier reveals open. If five or fewer lines would remain hidden on either side, Ziff shows those lines too. Definitions in other files open in a File tab at the reviewed source commit. Turn on **Settings → Diff display → Always open definitions in file view** to use File view for every jump.
- On the target side, **⌘-click** looks up the definition in the snapshot shown in the diff, which may be the merge base. For jumps into File view, Ziff follows Git renames and maps unchanged declaration lines to their source positions. If the file is missing or the definition cannot be mapped, you stay in the diff.
- SVG, JPEG, PNG, WebP, and GIF images show **Target** and **Source** previews in the diff. In File view, the reviewed image fits the pane. A checkerboard shows transparency. Animated GIFs and WebPs play while visible. Use the header button to pause or resume both sides together.
- Use the SVG or text icon in the header to switch between the preview and highlighted original source. Ziff remembers the choice separately for each diff file and open tab. Find results and notes on selected lines reveal the text automatically. SVG previews omit linked and embedded images. Malformed SVGs and SVGs over 4 MiB fall back to source. Ziff reads previews from Git and leaves Git LFS pointers unfetched.
- **Filters** contains include and exclude globs and five **Visibility** switches. Turn a switch off to hide its category. Hover over a preset to see its patterns. A file hidden by multiple rules must pass each rule to appear. An invalid glob keeps the last valid results visible. If whitespace filtering hides Python or YAML indentation changes, choose **Show whitespace** in the warning to reveal them. The header shows filtered additions and deletions for the active group, or for the whole review when there are no groups. Click the counts to compare file and line totals for **All files**, **After filters** across groups, and **Within group** when groups exist. The sidebar groups changed files into collapsible directories. As you scroll the diff, the tree reveals the file under the sticky header. **⌘P** opens a fuzzy finder for the files included by the review filters. Type a filename or path, including either path of a rename, use the arrow keys to choose, then press Enter. Escape returns to your previous field. The file sidebar stays docked. Drag its right edge to resize it when there’s room. Ziff remembers your preferred width. In narrow windows, code can extend past the right edge. Press **⌘B** to hide the sidebar and center the code, or press it again to restore the sidebar. Each launch starts with the sidebar visible.
- Side by side is the default for new settings. The viewer remembers your layout choice. Both diff modes wrap long lines. Side-by-side keeps the base and source aligned at a fixed divider. Choose a layout in **Settings → Diff display**. The Find and Collapse All buttons sit above the workspace. The current file header stays visible as you scroll. Click anywhere in the Diff header before the action buttons, including the file path, to fold or expand the file. To copy the repository-relative path, right-click the header and choose **Copy File Path**. Gaps of five or fewer hidden lines open automatically. The arrows reveal 20 unchanged lines at a time, including any remaining five or fewer lines in the same click. Select code and press **⌘F** to search for that text, including multiline blocks. A single click leaves the selection empty. Pressing **⌘F** again without a selection keeps the current query. Find searches both revisions across the filtered review, including unchanged context and collapsed files. Find stops after 10,000 distinct matches. Use Match Case, Whole Word, or Regex to narrow the results. Navigation reveals and centers the match below the floating search box. Use **⌘F** or the Find icon to open the floating search box and **⌘G** or **⇧⌘G** to move between matches. If the file sidebar would cut off Find or an inline draft, Ziff hides the sidebar when you open the control, resize the window or change zoom. Your input and focus stay in place. If Settings or Review Notes covers Find, press **⌘F** to dismiss the covering panel and focus the search box. Escape closes Find and clears the search even when a panel covers it. If Notes or Settings is open, another Escape closes the panel.
- Renamed or moved files start collapsed when their contents are unchanged. Click the header to see the entire file in one column in either diff layout. If the file also has edits, Ziff shows the usual diff. If a refresh removes the last edit and leaves only the rename, Ziff collapses the file and discards any unfinished inline draft on it. Saved notes stay intact.
- Right-click or Control-click code or a file in either sidebar to **Open in Editor** or **Copy File Path**. Choose **Copy File Path** on a folder in either sidebar to copy its path. In File view, you can also click the file header to copy its path. Both the menu and the header show a **File path copied** confirmation. Right-click or Control-click the header for **Copy File Path**, even when text is selected. The header also offers **Open in Editor** for loaded text and binary files. All paths are relative to the repository. Sidebar actions apply to the item you clicked and leave your text selection intact. In File view, you can also open the menu below the last line. With text selected in the document, the menu offers **Find** and **Copy**, plus **Add Note** in Diff view. When a diff has hidden lines, right-click its header, code, or sidebar entry and choose **Reveal all lines** to expand every gap in that file.
- In a diff with no text selected, choose **Open in File View** to open the source file in a permanent tab. Clicking code or a line number takes you to the corresponding source line. Opening from a header or the Diff sidebar keeps the tab’s previous position. An existing preview of that file becomes permanent, and other previews stay open. For files marked as deleted, you can still review the diff, copy the path, and add notes. The header and context menus omit **Open in Editor**. You can still open removed lines in files that remain in the source.
- Check the box in the file header to mark a file as reviewed. Turn off **Filters → Visibility → Reviewed files** to focus on the remaining changes. Checks are saved for the branch pair and follow unchanged file versions across commits.
- Click a code line or its number to see the author and date beside the worktree name. Hover over the author to read the commit subject, message, and timestamp in the author's time zone. Click the seven-character SHA to copy the full commit hash. Copying the same commit again flashes the confirmation. Copying a different commit replaces it. The base and source columns use their respective Git snapshots.
- Ziff uses [Tree-sitter rules modeled on Zed](assets/queries/README.md) with token colors and font styles from the corresponding VS Code themes. Tokens that depend on a language server can look different.
- Embedded code uses its own language rules. For example, a Markdown fence can contain TSX with a CSS template, and expressions inside that template keep their TSX colors.
- In Diff and File views, drag to select individual characters. Double-click to select a code word or triple-click to select a logical line, including its line break when present. Hold the last click and drag to extend by words or lines. Four clicks select the entire file on the clicked side, including folded lines. Shared lines in a unified diff use the source revision. In Diff view, **⌘A** still selects the visible diff for the file.
- While selecting text in Diff, File, Find, notes or documentation popovers, hold the pointer near the top or bottom edge to scroll. Move farther outside to scroll faster, or return to the center to stop.
- Choose **Add note** in a diff header to comment on the whole file. Each note appears above the first line and spans both columns in side-by-side view. You can save multiple notes per file.
- Select code and choose **Add note** to write beneath the selected range in Diff view. Enter and Shift+Enter insert a newline. The field grows to six visual lines, then scrolls. Scrolling away pins the draft to the nearest edge of the diff. Saved notes highlight the selected range in orange, including hidden lines when revealed. Use the inline actions or the Notes panel to edit, copy, resolve, or delete a note. In the panel, Edit opens the comment in its card. Save applies the edit and Escape cancels it.
- **Refresh** keeps your draft visible and disables typing and Save while the diff loads. You can still cancel. If refresh fails or is cancelled, you can continue editing. An edit to an imported comment follows the same comment to a renamed file. Ziff discards the draft if it cannot uniquely match the selected lines and their surrounding context, or if a replacement diff hides the inline draft’s file under your filters. If a remote update resolves a comment while you’re editing it in the Notes panel and **Resolved notes** is collapsed, Ziff discards that edit. Discarding a draft leaves the saved note intact.
- Click a card in the Notes panel, or focus it and press Enter, to center the corresponding note in the diff. For a resolved note, this reveals the original lines or the file header and keeps the note resolved. This works for collapsed or filtered files and preserves your filters and totals. If you change filters while editing inline, Ziff keeps the draft visible until you finish editing. Files and whitespace changes revealed only for the draft are then hidden again. You can also edit hidden files’ notes in the Notes panel. The external-link icon opens the corresponding source line in your selected editor. If Ziff can locate the file but can no longer place the note, it opens the first line. Ziff hides this icon when no supported editor is available and for files marked as deleted in the current comparison, including on older and resolved notes. Expand **Resolved notes** to read or reopen a resolved comment. Notes whose anchors become ambiguous retain their original location there.
- **Copy open notes** in the Notes panel copies the source branch and commit once, followed by the file path and comment for each open note. Notes on selected text also include line numbers. Copying a base-side note also includes the target branch and revision for the displayed lines, labeled as a merge base or a target commit. An outdated note uses its original location and commit.
- **Notes** and **Settings** open in a right panel that docks on wide windows and overlays the review on smaller ones. Click the same icon again or press **Escape** to close the panel. Use **Editor & appearance** to choose an editor, interface font, code font and code theme. Themes include GitHub, Monokai, [Monokai Light](https://github.com/anoff/vscode-monokai-light), VS Code Default (2026 light and dark), VS Code Light+/Dark+, Material Default and Ocean, Ayu Light/Mirage/Dark, Dracula, and Solarized.
- **Open in Editor** opens the local source file from either side of a diff, the file header, a sidebar, or a note. For renamed files, Ziff uses the new path. For removed lines, it jumps to the nearest surviving line. **Copy File Path** still uses the side you clicked.
- Ziff looks for the reviewed source branch in Git worktrees, including local branches that track the selected remote branch. Hover over the tree icon in the toolbar to see the linked checkout’s path. At the branch tip, the file opens with its local edits. For a pinned revision or a fallback checkout, Ziff asks before opening a local copy that differs from the review. Choose **Open anyway** or **Cancel**. If no local copy exists, Ziff shows an error.
- **Open files in** lists supported editors with executable launchers in Applications, your user Applications folder or PATH. If your preferred editor is unavailable, Ziff temporarily uses the first available editor in this order — Cursor, VS Code, Antigravity. Your preference takes effect again when the editor returns. If none are available, Ziff hides external editor actions. You can still open files in File view and copy paths.
- **Interface font** offers Google Sans, Manrope, General Sans, Hind, Inter, and the macOS system font. **Code font** changes diff text and note excerpts. Hover or use the arrow keys to preview a sentence or a TypeScript React snippet above the choices. Select a font to save it or press Escape to cancel. Choose Hack, Roboto Mono, JetBrains Mono, Fira Code, Menlo, or Droid Sans Mono. Consolas appears when installed on your Mac. Menlo is the default. The bundled font notices are in the application’s Resources folder.
- **Settings → Accent color** sets the color of controls and selections. Light themes keep the chosen color on solid buttons, switches and badges and adjust text and icons for contrast.
- **Settings → Background color** works independently of the accent. With **Follow code theme**, the window and file tree use the theme’s sidebar color, and Diff and File use its editor background. **Choose a swatch** to tint both backgrounds equally. File headers and hidden lines use shades of the editor background. On upgrade, the background starts with your previous accent.
- **Choose a swatch** restores the last custom color for that setting, even after switching to **Follow code theme**. Pick one of 10 hues and adjust Lightness and Saturation in 10% steps. **Preview** shows a filled **Note** button and a tinted **Done** option against the window background. Both samples update as you adjust the colors. Click outside or press **Enter** to save. Press **Escape** to undo changes made since opening the picker.
- **Settings → Diff display** includes **Show whitespace changes**, off by default. Turn it on to include indentation, trailing spaces, and blank-line edits. It also includes **Show folder line counts**, enabled by default. Each folder totals the added and removed lines in files matching the review filters, even when collapsed. Turn on **Show +/− beside line numbers** to add change markers in either diff layout.
- **Settings → Animations** lets you toggle **Diff / File transitions** (including the sliding indicator for Inline and Side by side), **Floating panels** (including hover tooltips, Find, Add note, and toast flashes), and **Side panels** (the file tree, Filters, Settings, and Notes) independently. All three are on by default.
- Hover for half a second to see the first tooltip. Move to another control within 150 ms and its tooltip appears immediately without animation. Long labels wrap at 480 px at 100% zoom, or sooner in a narrow window.
- When you repeat an action and get the same message, the visible toast flashes green for success, amber for a warning or red for an error. Copying a path or opening a file in an editor flashes the confirmation only for the same path. A different path replaces the previous confirmation with the same message. Timed messages restart their countdown. Errors stay until dismissed. Background updates never trigger a flash.
- The standard profile lives in `~/Library/Application Support/Ziff/Profiles/standard/`. Each integration has its own profile. Ziff stores preferences and the last checkout in `preferences.json` and workspace and review data in `reviews.sqlite`.

Run `ziff` anywhere inside a Git checkout to bring it into review. From another directory, the launcher opens the saved review. **⌘R** toggles Notes. The **View** menu controls the sidebar and zoom (75–200%). **⌘,** toggles Settings. **Ziff → Shortcuts…** opens a panel over the review where you can record, erase, or reset shortcuts. Use ↑ and ↓ to choose a command and Enter to record a new binding. Standard editing commands are available in **Edit**.

### Upgrading and recovering a profile

**One-time group reset.** The first upgrade to per-diff groups clears all old groups and group tab selections, including those for merge requests. Notes, reviewed-file checkmarks, comparisons and open files stay intact. Importing an older profile or restoring an older backup also skips its groups. Backups made after the upgrade retain new groups.

Ziff imports the profile’s original `review.json` once and leaves it unchanged. For a new profile it looks for earlier data in Ziff, Diffuse and Wallet Diff Viewer, in that order. Only the integration that owns the old discussions imports them and their shortcuts. Ziff reuses existing language servers installed by Diffuse. If there is no usable checkout, choose a Git repository in the opening window.

Ziff repairs damaged JSON automatically and shows a toast describing the result. It keeps readable settings and records, resets invalid settings and skips unreadable records. If the entire file is malformed, Ziff starts fresh for that file. After migration, resetting preferences leaves reviews intact. Ziff keeps the previous preferences in `preferences.json.bak` when repairing the file.

Ziff takes a verified snapshot of the review database after import. It keeps one rolling backup, `reviews.sqlite.bak`, and refreshes it when the database changes, hourly and on clean exit. If the database is missing or corrupt, Ziff restores the last usable snapshot and reports its time. Changes since that snapshot may be lost. If the backup is also missing or corrupt, Ziff starts with empty reviews. Damaged database files are kept separately in a `damaged-*` directory.

When storage is locked, inaccessible or from a newer version, Ziff avoids overwriting it. You can keep reviewing in memory. Changes made in memory may be lost when you quit. CLI writes that cannot be saved return `save_failed`.

### Review retention

Ziff expires reviewed-file checkmarks after **60 days** without opening or editing the comparison. Imported checkmarks get the full 60 days from migration. Changing settings and automatically refreshing a comparison do not restart the clock. Inactivity alone keeps notes, groups and the IDs of deleted imported comments.

In the background, Ziff checks for deleted branches. After two successful checks confirm the same branch is gone, Ziff removes the data that belonged only to that branch review, even before 60 days. It skips open and pinned reviews and preserves shared or uncertain records and merge request data. Remote checks reuse fresh branch listings from normal use. Cleanup never fetches, prunes or modifies Git refs.

## Large comparisons

The sidebar shows the filtered file tree as soon as its counts are ready. You can expand folders and select a file while the comparison loads. Ziff opens the selected file when the diff is ready. Code is readable before syntax highlighting finishes. Ziff prioritizes visible files and skips excluded files until you reveal them. Diff and File share highlighting for the same Git blob and language. On large files Ziff highlights visible lines first and reuses the parse tree as you scroll. Files over 12 MiB, individual lines over 128 KiB and regions that exceed the processing budget can appear as plain text. Search and annotations still use the full text.

## Language servers

When you view a supported file or diff, Ziff looks for an installed language server. If none is available and Ziff has never installed that server, it starts a background installation. Tabs and windows share the download. Opening Settings alone never starts one.

When an automatic download or Go build starts, the window that requested it shows a notice for eight seconds. Hover to pause the timer or click **Open Settings** to see that server. If the installation finishes while the notice is visible, the message changes to confirm success for the rest of those eight seconds.

Ziff starts warming an installed server as soon as a file's text is ready, including in single-click previews. First-time setup still waits 300 ms on a file tab unless you hover over a symbol or request a definition. When you cycle through recent tabs, Ziff waits until you release **Ctrl** before starting setup for the selected file.

Each window keeps up to four servers. Background warm-up and diagnostics give priority to servers you've used for navigation. Visiting a fifth project can still require a fresh start.

Ziff downloads tsgo for TypeScript and JavaScript (including TSX and JSX), rust-analyzer for Rust, ty for Python and Kotlin LSP for Kotlin. The Kotlin package includes its own runtime and is about 350 MB. Ziff builds gopls when Go is installed. Ziff checks for SourceKit-LSP from Xcode or an installed Swift toolchain when you open Settings or first use Swift. If the toolchain is missing, reopen Settings after installing it. Choosing **Disable** stops these checks until you choose **Enable**.

After a successful installation, Ziff remembers the server across restarts and version changes. If the server is deleted or Ziff needs a newer version, choose **Reinstall** in **Settings → Language servers**. If setup fails, a notice links to Settings, where you can choose **Retry**. Ziff skips further automatic attempts for that server until the next launch.

In **Settings → Language servers**, remove a managed server or disable a system server to stop it and prevent it from starting automatically. Disabling a system server leaves the executable in place.

Servers analyze the selected snapshot in a temporary directory. Local edits are included only on sides set to **Uncommitted changes**. Ziff reads local TypeScript and JavaScript aliases and workspace dependencies, Go modules, Cargo path dependencies, Python package paths, Swift targets and Kotlin packages. It generates restricted analysis configuration and excludes symlinks and project plugins. Ziff never installs project dependencies or runs reviewed build scripts, Gradle tasks, Swift package manifests or Rust procedural macros. Generated symbols and external packages may be unavailable.

In JavaScript and TypeScript, Ziff strikes through declarations marked with a JSDoc `@deprecated` tag. With tsgo enabled, Ziff also marks deprecated references and imports reported for each visible revision.

Holding ⌘ over an identifier on either side requests its definition immediately. After 75 ms on that identifier, Ziff starts preparing a single destination in the background. Moving within the identifier keeps the timer running. Leaving it or releasing ⌘ cancels preparation. Clicking skips the delay. If a server returns no definition, Ziff checks for a unique declaration linked by a tracked import. Only the server supplies hover types.

If a ⌘-click takes longer than 150 ms, a toast in the lower-left corner shows the current step or the server's progress until the destination opens. Dismiss the toast to hide it, or press **Esc** to cancel the lookup. Hovering and background warm-up don't show this toast.

If you ⌘-click again while **No definition in the reviewed source** is visible and the lookup finds no match, the message flashes in place and its three-second timer restarts.

## Install

Open `Ziff.pkg` in Finder and follow the Installer prompts. It installs the app in `/Applications` and puts `ziff` in `/usr/local/bin`, which is on the default macOS Terminal path. Open a new Terminal window and run `ziff` from a Git checkout.

If an earlier developer install still takes precedence in your shell, `command -v ziff` shows `~/.local/bin/ziff`. You can run the packaged launcher directly with `/usr/local/bin/ziff` or remove the old launcher to use `ziff` by name.

## CLI and agents

Start with `ziff --help` for a complete review workflow. Use `ziff group --help` to explore related commands or `ziff help note add` for a specific action. Help, version checks and discovery work without a running viewer or Git checkout.

Run `ziff actions --json` for the installed edition’s commands. Each built-in action includes its inputs, prerequisites, example, guidance and a JSON Schema for successful replies in `result_schema`. The catalog also provides a shared `error_schema` for failures. Use `ziff note add --help --json` to request just one action.

Check `ziff --version` for the build, edition and protocol. In JSON, `cli_version` identifies the build and the catalog’s `version` identifies the protocol.

If you replaced only `/Applications/Ziff.app` and still have the pre-1.5 system launcher, open the app and choose **Update CLI**. Approve the administrator prompt to update `/usr/local/bin/ziff` for all users. If you choose **Not Now**, the same option remains in Settings. The installer already updates both files. Ziff skips custom scripts, symlinks and paths writable by other users.

If help opens a window or prints nothing, check `command -v ziff` for a different launcher earlier on your PATH. You can also run `/Applications/Ziff.app/Contents/MacOS/Ziff --cli --help` directly. For a developer install, run `sh scripts/bundle.sh` followed by `sh scripts/install.sh` to update both the app and launcher.

```sh
ziff -C "$repo" compare --source topic --target main --source-rev worktree --json
ziff status --json
ziff note add --review "$review_id" --file src/app.rs --side source \
  --lines 41-45 --columns 2-6 --message "Check this range" --json
```

Use the `review` string from the successful comparison as `review_id`. An open command starts Ziff if necessary and reuses the existing window. A `ready` result identifies the mounted review. Each side reports a branch, revision kind, Git commit and displayed snapshot. The target snapshot can be a merge base. For an automatic same-branch comparison, `target.revision` is `auto`, `target.commit` identifies the branch tip and `target.snapshot` identifies the displayed base. Its `base_kind` is `first-parent` or `empty-tree`. Working snapshots have private IDs, with `commit` identifying the underlying HEAD. `status` and `note add` require a running viewer. A changed comparison invalidates the previous review ID. Inspect the new comparison before retrying a stale request. Save or cancel any unfinished note before switching reviews.

Inside a checkout, `ziff`, `ziff compare` and `ziff compare --json` resume its workspace. Use `ziff ./repo` or `ziff -C ./repo` to resume a different checkout. On a first visit Ziff compares the current branch against the repository default. A saved comparison that can’t load returns an error. A successful local restore returns `ready` before the remote check finishes.

Explicit comparison arguments take precedence. Use `ziff compare --source HEAD` to start a fresh comparison against the repository default. If that default is a remote branch, Ziff fetches its latest commit even when you omit `--target`, unless you pin the target revision. Use `--source-rev` and `--target-rev` with `latest`, `worktree` or a Git commit expression to keep branch identities while selecting revisions. Use `--mode direct` to pin the target tip for a direct comparison. For example, `ziff compare --source topic --source-rev HEAD~1 --target main --target-rev main~2` compares two commits.

Run `ziff compare --source topic --target topic` to see the newest commit’s changes. Ziff treats `topic` and `refs/heads/topic` as the same branch. Add `--source-rev HEAD~1` to see that commit against its own first parent. An explicit `--target-rev latest` follows the branch tip across refreshes and restarts. With both sides on Latest for the same branch, the diff is empty. Explicitly pinning both sides to the same commit also returns a successful empty diff.

When you pass a commit ID as `--source` or `--target` in direct mode, Ziff keeps that commit pinned. It uses the local branch pointing to the commit if there’s exactly one. If no local branch points to the commit, Ziff checks remote-tracking branches the same way. An inferred branch pair shares notes with that pair in the picker. It restores groups when you select the same pair of commits. Without a unique match, Ziff shows **Detached** and uses the commit ID for that side of the review.

Refreshing or reopening a saved review keeps its notes and groups even if a pinned branch disappears. The picker shows **Detached** for that side and loads the pinned commit as long as Git still has it. A fresh command checks current branch names and tips again.

Git-style shortcuts accept `ziff main...topic` for a merge-base comparison and `ziff main..topic` or `ziff main topic` for a direct comparison. An omitted side means `HEAD`. `ziff main` compares `main` directly to `HEAD`. Use `ziff ./path` to open a checkout, `-C DIR` to set the working directory and `--` before a revision named like a command.

Notes are local. Choose `source` or `base` and the repository-relative path on that side, including the old name for a rename on the base side. Lines are one-based and inclusive. Omit `--columns` for whole lines. Otherwise use one-based UTF-16 columns from the first line to the exclusive end on the last. Only ranges selectable in the diff are valid. A `saved` result confirms the write. Errors return a nonzero exit code and `error.code` and `error.message` with `--json`.

### Organize the current review

With Ziff running, read `review` from `ziff status --json`. Use it as `review_id` below. **Group list** includes every changed file, even when filtered. Follow each non-null `next_cursor` with `--cursor "$next_cursor"` to collect the remaining files and groups. A null `group_id` means Unassigned.

```sh
ziff group list --review "$review_id" --json

# Set version to the number returned by group list.
ziff group apply --review "$review_id" --if-version "$version" --plan - --json <<'JSON'
{
  "groups": [
    {"name": "Payments", "files": ["src/payment.ts", "src/receipt.ts"]},
    {"name": "API", "files": ["src/router.ts"]}
  ]
}
JSON
```

Use `name` to create a group or an existing group's numeric `id` to add files to it. For example, `{"groups":[{"id":2,"files":[0,"src/api.ts"]}]}` moves file ID 0 and the named path into group 2. Use the exact paths or file IDs from the listing. Each file may appear once. Omitted files keep their assignments.

Ziff validates and saves the entire batch together. A stale review or grouping version rejects the batch. Read the current status and groups again before retrying. A successful response includes the new version and the totals for named groups and assigned files.

## Building an integration

The standard launcher calls `ziff::run(ziff::AppConfig::default())`. To add a review service, create a separate Rust package with a path dependency on this checkout and its own committed lockfile. Supply one `integration::Integration` in `AppConfig`. Both packages build the same viewer.

- Implement `ReviewProvider` for your service. Validate links and match remotes locally. Return stable targets and a snapshot containing source, merge base, target tip and normalized discussions. Use the request operation for cancellable subprocesses. Return only errors safe to show in the UI.
- External reviews open at the reviewed source and merge base. Missing commits are fetched together. API requests have a 15-second budget, and Git fetch has five minutes including retries in both the app and CLI. The pickers use the matching Git remote, preferring `origin`. **Latest** always represents a verified remote tip. A reviewed commit behind that tip shows its SHA, as do unverified revisions and fork sources. Selecting the active **Latest** keeps the review open. Selecting any commit in the history pins it and switches to a regular comparison where **Refresh** follows unpinned remote branches.
- Return static `AgentAction` descriptors from `ReviewProvider::agent_actions` to expose commands under your provider ID. For example, `AgentAction::open_review("mr open", "Open a merge request")` reuses validation, authentication, link resolution, checkout matching and loading. The CLI accepts a URL and an optional `--select` choice ID. Custom descriptors declare inputs and a side-effect-free parser returning an `AgentIntent`. Discovery and both ends of the private, per-profile Unix socket use the same versioned registry. The running viewer owns review changes and note persistence.
- Implement `IntegrationUi` for the Settings section, command and review modal. Use the supplied `ReviewHost` for submission, refresh and notifications. Keep service-specific views and authentication in the launcher.
- Choose a stable provider ID. The application uses it for the profile directory and imported comment identities. A profile imports the original saved review once. Only the original provider should opt into importing legacy discussions and shortcuts through `owns_legacy_reviews`. The standard and integration profiles then evolve independently.
- Run `sh scripts/verify.sh` to check formatting, test the viewer with and without a synthetic provider, and build the standard launcher. Downstream GPUI tests can enable the `test-support` development feature to use `integration::test_window` with a temporary support directory.
- Use `sh scripts/bundle-app.sh <executable> <destination.app> [resource-script]` to stage a prebuilt executable. The optional script receives the staged app path before signing. Use `sh scripts/package-app.sh <signed.app> <destination.pkg>` to package that same bundle and verify its expanded contents.

## Publishing a version

### Prepare and test the installer

1. Start from the reviewed `master` branch. Set the same new version in `Cargo.toml` and `CFBundleShortVersionString` in `Info.plist`. Increment the numeric `CFBundleVersion` build number. Date the release notes in `CHANGELOG.md`.
2. Run the following from the repository root on the target Mac. Review the lockfile diff for unrelated dependency changes. Stop on any failed check.

```sh
cargo check
git diff -- Cargo.toml Cargo.lock Info.plist CHANGELOG.md
sh scripts/verify.sh
sh scripts/package.sh
plutil -extract CFBundleShortVersionString raw -o - dist/Ziff.app/Contents/Info.plist
lipo -archs dist/Ziff.app/Contents/MacOS/Ziff
shasum -a 256 dist/Ziff.pkg
```

3. Test `dist/Ziff.pkg` on a test Mac. Check that `/Applications/Ziff.app` opens and that `/usr/local/bin/ziff` opens the current Git checkout. The packager verifies the embedded app and launcher. The app uses an ad hoc signature. For public distribution with Gatekeeper trust, sign with Developer ID and notarize the release. Calculate the checksum again after any signing or stapling.

### Publish the source and installer

Commit the reviewed version files and release notes. For a source-only sync, skip the version bump and packaging steps. Check the remote URLs and review all outgoing commits before pushing. These commands assume the maintainer checkout names its two remotes `origin` and `github`.

```sh
git status --short --branch
git remote -v
git fetch origin master
git fetch github master
git log --oneline origin/master..master
git log --oneline github/master..master
```

Once you have reviewed the commits, push and verify both branches.

```sh
git push origin master
git push github master
git rev-parse master
git ls-remote origin refs/heads/master
git ls-remote github refs/heads/master
```

All three commit IDs should match. If a push is rejected, reconcile the histories and rerun verification before retrying. A Git push publishes source only. Distribute the verified installer separately with its version, architecture, commit ID and SHA-256 checksum.

### Rebuild a previous installer

Packaging replaces the local app and installer without archiving older builds. To rebuild a release, check out its recorded commit in a clean Git worktree on a Mac with the target architecture. Run `sh scripts/package.sh` there and repeat the installer checks above. Calculate a fresh checksum because the rebuilt package can differ from the original.

## Build

Install stable Rust with rustup and select a full Xcode installation. Check `xcrun metal --version`. With Xcode 26 the optional compiler can be installed using `xcodebuild -downloadComponent MetalToolchain`.

```sh
cargo run --locked
cargo test --locked
sh scripts/bundle.sh
sh scripts/install.sh
```

Run `sh scripts/package.sh` to build `dist/Ziff.pkg` for the build Mac’s architecture. This produces a local installer with an ad hoc-signed app. Distribution to other Macs requires Developer ID signing and Apple notarization.

The bundle uses the prebuilt `assets/AppIcon.icns`. After editing `assets/app-icon.svg`, regenerate the icon from a terminal outside the workspace sandbox with `cargo run --locked --release --example app_icon -- assets/AppIcon.icns`.

The optional live server tests run with `cargo test --locked --lib -- lsp::tests::real_ --ignored --nocapture`. They use installed tools or pinned archives named `tsgo`, `rust-analyzer`, `ty` and `kotlin` in `DIFFUSE_TEST_LSP_PACKAGES`. Set `DIFFUSE_TEST_TSGO` to a local tsgo executable for the TypeScript language server tests. Set `DIFFUSE_TEST_TSGO_ARCHIVE` to the tsgo archive for the separate TypeScript installation and hover tests.

The bundle script produces a locally signed Apple Silicon app on an Apple Silicon Mac. Production code uses GPUI, GPUI Component, Tree-sitter, globset, and the installed Git executable. Zed’s [language layer](https://github.com/zed-industries/zed/blob/main/crates/language/Cargo.toml) uses Tree-sitter and globset, and its [buffer diff layer](https://github.com/zed-industries/zed/blob/main/crates/buffer_diff/Cargo.toml) uses imara-diff. The viewer reads Git’s merge-base patches directly to keep displayed changes and counts aligned with the repository.

The file picker uses Nucleo fuzzy matching. The branch dropdowns follow Zed’s [branch picker](https://github.com/zed-industries/zed/blob/main/crates/git_ui/src/branch_picker.rs). The navigation and comment interactions follow Zed’s active-file reveal, ranked file picker, and range-anchored review comments. [Project panel](https://github.com/zed-industries/zed/blob/main/crates/project_panel/src/project_panel.rs#L699-L707) · [File finder](https://github.com/zed-industries/zed/blob/main/crates/file_finder/src/file_finder.rs#L1254-L1299) · [Inline review comments](https://github.com/zed-industries/zed/blob/main/crates/editor/src/git.rs#L163-L183)

Interface icons come from [Tabler Icons v3.31.0](https://github.com/tabler/tabler-icons/tree/v3.31.0), bundled under the MIT license. The external-link button opens a file in the editor selected in Settings.

Settings displays the VS Code application mark and the Cursor and Antigravity marks from [Lobe Icons](https://github.com/lobehub/lobe-icons). The latter are bundled with their MIT notice.

File-type artwork is bundled from Bearded Icons 1.22.0. The original manifest selects light and dark icons, with language associations from VS Code’s bundled language extensions. The pack’s license is included in the application’s Resources folder. [Bearded Icons](https://github.com/BeardedBear/bearded-icons)
