use super::*;
use crate::{
    groups::{Assignment, Groups, Removal, Scope, Subject, UNASSIGNED, UNASSIGNED_NAME},
    interface::file_tabs::{TabAction, TabEvent, TabScroll},
    shortcuts::FileTabCommand,
    snapshot::TabId,
};
use anyhow::{Result, ensure};

pub(super) enum WriteMode {
    Interactive,
    Durable,
}

enum GroupNavigation {
    Stay,
    First,
    Follow(usize),
}

#[derive(Default)]
pub(super) struct GroupFilter {
    owners: Vec<usize>,
    has_unassigned: bool,
    active: usize,
    pub(super) grouped: bool,
}

impl GroupFilter {
    pub fn includes(&self, index: usize) -> bool {
        self.owner(index) == self.active
    }
    fn owner(&self, index: usize) -> usize {
        self.owners.get(index).copied().unwrap_or(UNASSIGNED)
    }
}

#[derive(Default)]
pub(crate) struct GroupView {
    pub(super) scope: Option<Scope>,
    pub data: Groups,
    pub(super) filter: GroupFilter,
    recent: Vec<usize>,
    cycling: bool,
    pub version: u64,
}

impl GroupView {
    pub fn active(&self) -> usize {
        self.filter.active
    }
    pub fn visible(&self) -> bool {
        !self.data.named.is_empty()
    }
    pub fn owner(&self, file: usize) -> usize {
        self.filter.owner(file)
    }
    pub fn assigned_count(&self) -> usize {
        self.filter
            .owners
            .iter()
            .filter(|&&id| id != UNASSIGNED)
            .count()
    }
    pub fn empty(&self) -> bool {
        self.visible() && !self.filter.owners.contains(&self.active())
    }

    pub(crate) fn tabs(&self) -> impl Iterator<Item = (usize, &str)> {
        self.filter
            .has_unassigned
            .then_some((UNASSIGNED, UNASSIGNED_NAME))
            .into_iter()
            .chain(self.data.named.iter().map(|g| (g.id, g.name.as_str())))
    }

    fn load_filter(&self, scope: &Scope, data: &Groups, review: &Review) -> GroupFilter {
        let owners = data.membership(review);
        let has_unassigned = owners.contains(&UNASSIGNED);
        let active = if self.scope.as_ref() == Some(scope)
            && data.named.iter().any(|g| g.id == self.active())
        {
            self.active()
        } else if data.named.is_empty() || has_unassigned {
            UNASSIGNED
        } else {
            let occupied: HashSet<_> = owners.iter().copied().collect();
            data.named
                .iter()
                .find(|g| occupied.contains(&g.id))
                .unwrap_or(&data.named[0])
                .id
        };
        GroupFilter {
            owners,
            has_unassigned,
            active,
            grouped: !data.named.is_empty(),
        }
    }

    // Only compare file indices across edits of the same mounted review.
    fn assignment_destination(&self, next: &GroupFilter) -> Option<usize> {
        if self.active() != UNASSIGNED || next.active == UNASSIGNED {
            return None;
        }
        let mut moved = next
            .owners
            .iter()
            .enumerate()
            .filter(|(i, _)| self.owner(*i) == UNASSIGNED)
            .map(|(_, &owner)| owner);
        let first = moved.next()?;
        moved.all(|owner| owner == first).then_some(first)
    }

    pub(super) fn preview(&self, state: &State, review: &Review, scope: &Scope) -> GroupFilter {
        let mut data = state.groups.load(scope);
        data.reconcile(review);
        self.load_filter(scope, &data, review)
    }

    fn visit(&mut self, id: usize) {
        self.cycling = false;
        self.recent.retain(|&other| other != id);
        self.recent.insert(0, id);
    }

    pub(super) fn finish_cycle(&mut self) {
        if self.cycling {
            self.visit(self.active());
        }
    }

    fn install(&mut self, scope: Scope, data: Groups, filter: GroupFilter) {
        if self.scope.as_ref() != Some(&scope) {
            self.recent.clear();
        }
        self.filter = filter;
        self.data = data;
        self.scope = Some(scope);
        let tabs: Vec<_> = self.tabs().map(|(id, _)| id).collect();
        let mut missing: HashSet<_> = tabs.iter().copied().collect();
        self.recent.retain(|id| missing.remove(id));
        self.recent
            .extend(tabs.into_iter().filter(|id| missing.contains(id)));
        self.visit(self.active());
        self.version += 1;
    }

    pub(crate) fn index(&self) -> usize {
        self.tabs()
            .position(|(id, _)| id == self.active())
            .unwrap_or_default()
    }
}

#[derive(Clone)]
pub(crate) enum GroupDialog {
    Create {
        subject: Subject,
        error: Option<String>,
    },
    Close {
        request: CloseTabs,
        return_focus: Option<FocusHandle>,
    },
}

impl GroupDialog {
    pub(crate) fn current(&self, view: &Viewer) -> bool {
        match self {
            Self::Create { .. } => view.can_edit_groups() && !view.files.enabled,
            Self::Close { request, .. } => request.menu.current(view),
        }
    }
}

impl Viewer {
    pub(crate) fn can_edit_groups(&self) -> bool {
        self.groups_ready()
    }

    pub(crate) fn groups_ready(&self) -> bool {
        !self.review.head.is_empty()
            && self.pending.is_none()
            && self.review_load.is_none()
            && self.incoming.is_none()
    }

    pub(super) fn load_groups(&mut self, cx: &mut Context<Self>) -> bool {
        let scope = Scope::for_review(&self.review, self.session.as_ref());
        let mut data = self.state.groups.load(&scope);
        let changed = data.reconcile(&self.review);
        if changed {
            self.state.groups.replace(&scope, data.clone());
        }
        let filter = self.groups.load_filter(&scope, &data, &self.review);
        self.groups.install(scope, data, filter);
        self.sync_group_tabs(TabScroll::RevealActive, cx);
        changed
    }

    fn sync_group_tabs(&mut self, scroll: TabScroll, cx: &mut Context<Self>) {
        self.group_tabs
            .update(cx, |tabs, cx| tabs.set_groups(&self.groups, scroll, cx));
    }

    fn save_groups(&mut self, next: Groups, cx: &mut Context<Self>) -> Result<()> {
        self.commit_groups(next, WriteMode::Interactive, cx)
    }
    pub(super) fn commit_groups(
        &mut self,
        next: Groups,
        mode: WriteMode,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            self.groups_ready(),
            "Wait for the comparison to finish loading."
        );
        if next == self.groups.data {
            return Ok(());
        }
        let scope = self.groups.scope.clone().expect("mounted comparison");
        let previous = self.state.groups.replace(&scope, next.clone());
        match mode {
            WriteMode::Interactive => self.save_review(crate::store::Change::Groups),
            WriteMode::Durable => {
                if let Err(e) = self
                    .storage
                    .write(&mut self.state, crate::store::Change::Groups)
                {
                    self.state.groups.replace(&scope, previous);
                    return Err(e);
                }
            }
        }
        let mut filter = self.groups.load_filter(&scope, &next, &self.review);
        if let Some(GroupDialog::Close { request, .. }) = self.group_dialog.as_deref()
            && request.action == CloseAction::Others
        {
            filter.active = request.menu.clicked.0;
        }
        let navigation = self.prepare_group_navigation(&mut filter);
        // A close can insert Unassigned, changing the index of the same group.
        let scroll = match (&navigation, self.group_dialog.as_deref()) {
            (GroupNavigation::Stay, Some(GroupDialog::Close { .. })) => TabScroll::Preserve,
            _ => TabScroll::RevealActive,
        };
        self.groups.install(scope, next, filter);
        self.workspace_changed(cx);
        self.sync_group_tabs(scroll, cx);
        self.refresh_group(navigation, cx);
        Ok(())
    }

    fn prepare_group_navigation(&mut self, next: &mut GroupFilter) -> GroupNavigation {
        if self.groups.active() == next.active {
            return GroupNavigation::Stay;
        }
        if let Some(destination) = self.groups.assignment_destination(next) {
            next.active = destination;
            // Check the outgoing group before refiltering can reveal the draft again.
            if let Some(anchor) = self.visible_inline_draft()
                && self.shown.binary_search(&anchor.file()).is_err()
            {
                self.discard_note_draft();
            }
            let current = self
                .active_file
                .filter(|i| self.shown.binary_search(i).is_ok());
            if let Some(file) = current.or_else(|| self.shown.first().copied()) {
                return GroupNavigation::Follow(file);
            }
        }
        GroupNavigation::First
    }

    fn refresh_group(&mut self, navigation: GroupNavigation, cx: &mut Context<Self>) {
        let previous = self.active_file;
        self.refilter(cx);
        let wanted = match navigation {
            GroupNavigation::Stay => {
                if previous.is_some_and(|i| self.shown.binary_search(&i).is_ok()) {
                    return;
                }
                previous.unwrap_or_default()
            }
            GroupNavigation::First => 0,
            GroupNavigation::Follow(file) => file,
        };
        let pos = self.shown.partition_point(|&i| i < wanted);
        self.active_file = self.shown.get(pos).or_else(|| self.shown.last()).copied();
        if let Some(i) = self.active_file {
            self.tree.reveal(i, &self.review.files[i].path);
            let header = self.rows.partition_point(|row| row.file() < i);
            self.scroll.scroll_to(ListOffset {
                item_ix: header,
                offset_in_item: px(0.),
            });
        }
    }

    pub(crate) fn assign_group(&mut self, subject: Subject, to: usize, cx: &mut Context<Self>) {
        let mut next = self.groups.data.clone();
        let files = subject.files(&self.review);
        if to == UNASSIGNED {
            next.remove(
                &self.review,
                Removal {
                    from: self.groups.active(),
                    files: &files,
                },
            );
        } else if let Err(e) = next.assign(&self.review, Assignment { files: &files, to }) {
            self.warn(e.to_string(), cx);
            return;
        }
        if let Err(e) = self.save_groups(next, cx) {
            self.warn(e.to_string(), cx)
        }
    }

    pub(crate) fn open_group_dialog(
        &mut self,
        dialog: GroupDialog,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !dialog.current(self) {
            return;
        }
        self.dismiss_picker(w, cx);
        self.dismiss_diff_menu(w, cx);
        self.hover.reset();
        self.cancel_definition();
        self.commit_swatches();
        if matches!(dialog, GroupDialog::Create { .. }) {
            self.set_field(self.ui.quick.clone(), "", w, cx);
            self.ui.quick.update(cx, |input, cx| input.focus(w, cx));
        } else {
            self.set_focus_visible(true, cx);
            w.focus(&self.group_confirm_focus);
        }
        self.group_dialog = Some(Rc::new(dialog));
        cx.notify();
    }

    pub(crate) fn dismiss_group_dialog(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(dialog) = self.group_dialog.take() {
            let target = match dialog.as_ref() {
                GroupDialog::Close {
                    return_focus: Some(button),
                    ..
                } if dialog.current(self) => button,
                GroupDialog::Close {
                    return_focus: Some(_),
                    ..
                } => {
                    let strip = if self.files.enabled {
                        &self.file_tabs
                    } else {
                        &self.group_tabs
                    };
                    strip.read(cx).active_focus().unwrap_or(&self.focus)
                }
                _ => &self.focus,
            };
            w.focus(target);
            cx.notify();
        }
    }

    pub(super) fn clear_group_error(&mut self) {
        if let Some(dialog) = &mut self.group_dialog
            && matches!(dialog.as_ref(), GroupDialog::Create { error: Some(_), .. })
            && let GroupDialog::Create { error, .. } = Rc::make_mut(dialog)
        {
            *error = None;
        }
    }

    fn dialog_result(&self, cx: &App) -> Result<Groups> {
        let mut next = self.groups.data.clone();
        match self.group_dialog.as_deref().expect("open group dialog") {
            GroupDialog::Create { subject, .. } => {
                let to = next.create(&self.ui.quick.read(cx).value())?;
                next.assign(
                    &self.review,
                    Assignment {
                        to,
                        files: &subject.files(&self.review),
                    },
                )?;
            }
            GroupDialog::Close { request, .. } => {
                next.close_matching(|id| request.closes(TabId(id)))
            }
        }
        Ok(next)
    }

    pub(crate) fn confirm_group(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.group_dialog.clone() else {
            return;
        };
        if !dialog.current(self) {
            self.dismiss_group_dialog(w, cx);
            return;
        }
        if let GroupDialog::Close { request, .. } = dialog.as_ref()
            && request.menu.mode == WorkspaceMode::File
        {
            self.dismiss_group_dialog(w, cx);
            self.close_matching_files(|id| request.closes(id), w, cx);
            return;
        }
        match self
            .dialog_result(cx)
            .and_then(|next| self.save_groups(next, cx))
        {
            Ok(()) => self.dismiss_group_dialog(w, cx),
            Err(e) => {
                if let Some(dialog) = &mut self.group_dialog
                    && let GroupDialog::Create { error, .. } = Rc::make_mut(dialog)
                {
                    *error = Some(e.to_string());
                    cx.notify();
                } else {
                    self.warn(e.to_string(), cx);
                }
            }
        }
    }

    pub(super) fn restore_group(&mut self, id: usize, cx: &mut Context<Self>) {
        if self.groups.tabs().any(|(key, _)| key == id) {
            self.groups.visit(id);
            self.select_group(id, cx);
        }
    }

    fn activate_group(&mut self, id: usize, cx: &mut Context<Self>) {
        self.workspace_changed(cx);
        self.groups.filter.active = id;
        self.group_tabs
            .update(cx, |tabs, cx| tabs.activate(Some(self.groups.index()), cx));
    }

    fn select_group(&mut self, id: usize, cx: &mut Context<Self>) {
        if id != self.groups.active() {
            self.activate_group(id, cx);
            self.refresh_group(GroupNavigation::First, cx);
        }
    }

    pub(super) fn follow_note_group(&mut self, file: usize, cx: &mut Context<Self>) -> bool {
        let id = self.groups.owner(file);
        if id == self.groups.active() {
            return false;
        }
        self.groups.visit(id);
        self.activate_group(id, cx);
        // Note navigation supplies its own destination instead of the first file.
        self.refilter(cx);
        true
    }

    pub(super) fn on_group_tab(
        &mut self,
        _: &Entity<FileTabStrip>,
        event: &TabEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.enabled
            || !self.groups_ready()
            || self.group_dialog.is_some()
            || event.activation != self.groups.version
        {
            return;
        }
        match event.action {
            TabAction::Menu { id, position } => self.open_tab_menu(id, position, w, cx),
            TabAction::Activate(id) | TabAction::Promote(id) => {
                self.groups.visit(id.0);
                self.select_group(id.0, cx);
                w.focus(&self.focus);
            }
            TabAction::Close { id, keyboard } if id.0 != UNASSIGNED => {
                let Some(tab) = TabMenu::new(self, id) else {
                    return;
                };
                let return_focus = if keyboard { w.focused(cx) } else { None };
                self.open_group_dialog(
                    GroupDialog::Close {
                        request: tab.request(CloseAction::One),
                        return_focus,
                    },
                    w,
                    cx,
                )
            }
            _ => {}
        }
    }

    pub(crate) fn group_tab_command(
        &mut self,
        cmd: &FileTabCommand,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use FileTabCommand::*;
        if matches!(cmd, Close) {
            if !self.files.enabled
                && let Some(tab) = TabMenu::new(self, TabId(self.groups.active()))
            {
                self.request_tab_close(tab.request(CloseAction::One), w, cx);
            }
            return;
        }
        let count = self.groups.tabs().count();
        if count == 0 {
            return;
        }
        let focus_tab = self.group_tabs.read(cx).focus.contains_focused(w, cx);
        let index = self.groups.index();
        let id = match *cmd {
            Cycle(dir) if self.state.cycle_recent_tabs => {
                let order = &self.groups.recent;
                let Some(i) = order.iter().position(|id| *id == self.groups.active()) else {
                    return;
                };
                let id = order[dir.step(i, order.len())];
                self.groups.cycling = true;
                id
            }
            command => {
                let next = match command {
                    Adjacent(dir) | Cycle(dir) => dir.step(index, count),
                    Last => count - 1,
                    Position(i) if i < count => i,
                    _ => return,
                };
                let Some((id, _)) = self.groups.tabs().nth(next) else {
                    return;
                };
                self.groups.visit(id);
                id
            }
        };
        self.select_group(id, cx);
        if focus_tab && let Some(tab) = self.group_tabs.read(cx).active_focus() {
            w.focus(tab);
        } else {
            w.focus(&self.focus);
        }
    }
}
