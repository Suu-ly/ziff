use gpui::{App, Menu, MenuItem, OsAction};
gpui::actions!(
    review,
    [
        QuickOpen,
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
pub fn set_menus(cx: &mut App) {
    let menu = |name: &'static str, items| Menu {
        name: name.into(),
        items,
    };
    cx.set_menus(vec![
        menu(
            "Diffuse",
            vec![
                MenuItem::action("About Diffuse", AboutApp),
                MenuItem::separator(),
                MenuItem::action("Settings…", Preferences),
                MenuItem::action("Shortcuts…", ShowShortcuts),
                MenuItem::separator(),
                MenuItem::action("Hide Diffuse", HideApp),
                MenuItem::separator(),
                MenuItem::action("Quit Diffuse", Quit),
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
        menu(
            "Review",
            vec![
                MenuItem::action("Quick Open Changed File…", QuickOpen),
                MenuItem::action("Find…", FindChanges),
                MenuItem::action("Next Match", NextMatch),
                MenuItem::action("Previous Match", PreviousMatch),
            ],
        ),
    ]);
}
