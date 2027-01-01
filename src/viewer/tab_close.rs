use super::*;
use crate::{groups::UNASSIGNED, snapshot::TabId};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CloseAction {
    One,
    Others,
    All,
}

impl CloseAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::One => "Close",
            Self::Others => "Close Others",
            Self::All => "Close All",
        }
    }
}

// Keep the menu and its confirmation tied to the same set of tabs.
#[derive(Clone)]
pub(crate) struct TabMenu {
    pub clicked: TabId,
    pub mode: WorkspaceMode,
    activation: u64,
    version: u64,
    eligible: Vec<TabId>,
}

impl TabMenu {
    pub fn new(view: &Viewer, clicked: TabId) -> Option<Self> {
        let mode = view.mode();
        let (version, eligible) = match mode {
            WorkspaceMode::Diff => {
                if !view.groups_ready()
                    || !view.groups.visible()
                    || !view.groups.tabs().any(|(id, _)| id == clicked.0)
                {
                    return None;
                }
                (
                    view.groups.version,
                    view.groups.data.named.iter().map(|g| TabId(g.id)).collect(),
                )
            }
            WorkspaceMode::File => {
                view.files.tab_index(clicked)?;
                (
                    view.files.generation,
                    view.files.tabs.iter().map(|t| t.id).collect(),
                )
            }
        };
        Some(Self {
            clicked,
            mode,
            activation: view.workspace_activation,
            version,
            eligible,
        })
    }

    pub fn current(&self, view: &Viewer) -> bool {
        self.activation == view.workspace_activation
            && self.mode == view.mode()
            && match self.mode {
                WorkspaceMode::Diff => view.groups_ready() && self.version == view.groups.version,
                WorkspaceMode::File => {
                    !view.is_loading(LoadTrigger::Repository)
                        && self.version == view.files.generation
                        && self
                            .eligible
                            .iter()
                            .copied()
                            .eq(view.files.tabs.iter().map(|t| t.id))
                }
            }
    }

    pub fn count(&self, action: CloseAction) -> usize {
        let one = usize::from(self.mode == WorkspaceMode::File || self.clicked.0 != UNASSIGNED);
        match action {
            CloseAction::One => one,
            CloseAction::Others => self.eligible.len() - one,
            CloseAction::All => self.eligible.len(),
        }
    }

    pub fn request(self, action: CloseAction) -> CloseTabs {
        let action = if self.mode == WorkspaceMode::Diff
            && self.clicked.0 == UNASSIGNED
            && action == CloseAction::Others
        {
            CloseAction::All
        } else {
            action
        };
        CloseTabs { menu: self, action }
    }
}

#[derive(Clone)]
pub(crate) struct CloseTabs {
    pub menu: TabMenu,
    pub action: CloseAction,
}

impl CloseTabs {
    pub fn count(&self) -> usize {
        self.menu.count(self.action)
    }

    pub fn closes(&self, id: TabId) -> bool {
        match self.action {
            CloseAction::One => id == self.menu.clicked,
            CloseAction::Others => id != self.menu.clicked,
            CloseAction::All => true,
        }
    }
}

impl Viewer {
    pub(crate) fn request_tab_close(
        &mut self,
        request: CloseTabs,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !request.menu.current(self) || request.count() == 0 {
            return;
        }
        if request.menu.mode == WorkspaceMode::File && request.count() == 1 {
            self.close_matching_files(|id| request.closes(id), w, cx);
            return;
        }
        self.open_group_dialog(
            GroupDialog::Close {
                request,
                return_focus: w.focused(cx),
            },
            w,
            cx,
        );
    }
}
