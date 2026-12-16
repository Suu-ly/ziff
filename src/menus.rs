use gpui::{App, Menu, MenuItem, OsAction};
gpui::actions!(
    review,
    [
        QuickOpen,
        OpenExternal,
        FindChanges,
        Preferences,
        Quit,
        ToggleNotes,
        ZoomIn,
        ZoomOut,
        ActualSize,
        ShowShortcuts,
        HideApp,
        AboutApp,
        PastePlain,
        MenuUndo,
        MenuRedo,
        MenuCut,
        MenuCopy,
        MenuPaste,
        MenuDelete,
        MenuSelectAll,
        NextMatch,
        PreviousMatch,
        SaveNote,
        ToggleSidebar,
        ToggleWorkspaceView,
        DismissPanel
    ]
);
pub fn set_menus(cx: &mut App, external: Option<&'static str>) {
    let mut review = vec![MenuItem::action("Quick Open Changed File…", QuickOpen)];
    if let Some(label) = external {
        review.push(MenuItem::action(format!("{label}…"), OpenExternal));
    }
    review.extend([
        MenuItem::action("Find…", FindChanges),
        MenuItem::action("Next Match", NextMatch),
        MenuItem::action("Previous Match", PreviousMatch),
    ]);
    let menu = |name: &'static str, items| Menu {
        name: name.into(),
        items,
    };
    cx.set_menus(vec![
        menu(
            "Ziff",
            vec![
                MenuItem::action("About Ziff", AboutApp),
                MenuItem::separator(),
                MenuItem::action("Settings…", Preferences),
                MenuItem::action("Shortcuts…", ShowShortcuts),
                MenuItem::separator(),
                MenuItem::action("Hide Ziff", HideApp),
                MenuItem::separator(),
                MenuItem::action("Quit Ziff", Quit),
            ],
        ),
        menu(
            "Edit",
            vec![
                MenuItem::os_action("Undo", MenuUndo, OsAction::Undo),
                MenuItem::os_action("Redo", MenuRedo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", MenuCut, OsAction::Cut),
                MenuItem::os_action("Copy", MenuCopy, OsAction::Copy),
                MenuItem::os_action("Paste", MenuPaste, OsAction::Paste),
                MenuItem::action("Paste and Match Style", PastePlain),
                MenuItem::action("Delete", MenuDelete),
                MenuItem::separator(),
                MenuItem::os_action("Select All", MenuSelectAll, OsAction::SelectAll),
            ],
        ),
        menu(
            "View",
            vec![
                MenuItem::action("Toggle Diff / File View", ToggleWorkspaceView),
                MenuItem::action("Toggle File Sidebar", ToggleSidebar),
                MenuItem::action("Toggle Review Notes", ToggleNotes),
                MenuItem::separator(),
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
                MenuItem::action("Actual Size", ActualSize),
            ],
        ),
        menu("Review", review),
    ]);
}
