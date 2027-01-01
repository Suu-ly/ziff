mod agent;
mod definition;
mod deprecations;
mod external;
mod files;
mod find;
mod groups;
pub(crate) use groups::{GroupDialog, GroupView};
mod highlighting;
mod hover;
mod loading;
pub(crate) use loading::ReviewCounts;
mod notes;
mod occurrences;
pub(crate) use occurrences::Mark as Occurrence;
mod progress;
mod recovery;
mod refresh;
mod resume;
mod revisions;
mod server_notices;
mod tab_close;
pub(crate) use tab_close::{CloseAction, CloseTabs, TabMenu};
mod workspace;
use crate::integration::{Integration, ReviewHost, ReviewSession};
use crate::interface::LineNumberWidths;
use crate::interface::settings_menu::{SettingTrigger, SettingsMenu};
use crate::search::{Index, Options, Results};
use crate::{
    annotations::{Anchor, NoteIndex},
    git::{self, Kind, Review},
    interface::file_tabs::FileTabStrip,
    interface::keyboard::{ChoiceFocus, PopupKeys},
    motion::{IconMotion, Slide, SwitchMotion},
    navigation::{FilePicker, FileTree, PickerKind, RefSide},
    store::{Filter, Note, Pos, Side, State},
    theme::{ColorChoice, ColorSetting, InterfaceColors, Palette, Swatch},
};
use gpui::{prelude::*, *};
use gpui_component::{
    Theme, ThemeMode, VirtualListScrollHandle,
    input::{InputEvent, InputState},
};
use server_notices::SuccessTarget;
pub(crate) use server_notices::{ServerMessage, ServerToast, ToastFrame, ToastKind, ToastOrigin};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
pub(crate) use workspace::{DocumentTarget, WorkspaceFrame, WorkspaceMode};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectionOrigin {
    TreeClick,
    Navigation,
}

enum FilterChange {
    Preferences,
    NewComparison,
}

pub const SUPPORT_WIDTH: f32 = 360.;
pub const PANE_GAP: f32 = 12.;
pub const RESIZE_HANDLE: f32 = 10.;
pub const FLOATING_INSET: f32 = 4.;
const MIN_SIDEBAR_WIDTH: f32 = 220.;
const MIN_DOCUMENT_WIDTH: f32 = 416.;
const DOCUMENT_SPACE: f32 = MIN_DOCUMENT_WIDTH + 2. * PANE_GAP;

pub use crate::menus::*;
pub(crate) use files::FileDestination;
pub(crate) use hover::{CodePointer, CodeWord};
pub(crate) use notes::NoteExit;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Review,
    Settings,
    Notes,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DiffReveal {
    Visible(usize),
    Note(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Header(usize),
    Info(usize),
    Image(usize),
    Gap(usize, usize),
    Code(usize, Option<usize>, Option<usize>),
    Note(usize, usize),
    Draft(usize),
    End(usize),
}
impl Row {
    pub(crate) fn contains_line(self, file: usize, line: usize) -> bool {
        matches!(self, Self::Code(f, a, b) if f == file && (a == Some(line) || b == Some(line)))
    }

    pub fn file(self) -> usize {
        match self {
            Self::Header(i)
            | Self::Image(i)
            | Self::Info(i)
            | Self::Gap(i, _)
            | Self::Code(i, ..)
            | Self::Note(i, _)
            | Self::Draft(i)
            | Self::End(i) => i,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Quick,
    Find,
    Include,
    Exclude,
    Branches,
    Commits,
}
pub struct Inputs {
    pub quick: Entity<InputState>,
    pub find: Entity<InputState>,
    pub include: Entity<InputState>,
    pub exclude: Entity<InputState>,
    pub branches: Entity<InputState>,
    pub commits: Entity<InputState>,
    pub note: Entity<InputState>,
    pub note_scroll: ScrollHandle,
}
impl Inputs {
    pub const INCLUDE_HINT: &str = "e.g. src/**,*.tsx";
    pub const EXCLUDE_HINT: &str = "e.g. *.json,*.md";
    pub const NOTE_HINT: &str = "What needs to change?";
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LoadTrigger {
    Repository,
    Refresh,
    Picker(PickerKind),
}

#[derive(Clone)]
pub struct ComparisonRequest {
    pub source: String,
    pub target: String,
    pub pins: git::RevisionPins,
    remote: git::ReviewRemote,
    pub trigger: LoadTrigger,
    origin: ToastOrigin,
    fetch: Option<(RefSide, git::RemoteBranch)>,
}

pub struct ColorPickerUi {
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub focus: FocusHandle,
    pub controls: [FocusHandle; 3],
    pub scroll: ScrollHandle,
    pub motion: crate::motion::ChoiceMotion,
    pub hue_motion: crate::motion::ChoiceMotion,
}

#[derive(Clone, Copy)]
pub(crate) struct ColorEdit {
    pub setting: ColorSetting,
    pub choice: ColorChoice,
}

struct RangeProjection {
    file: usize,
    range: std::ops::Range<usize>,
    diff: Option<crate::whitespace::WhitespaceDiff>,
}

// A draft can temporarily take over a reveal made by navigating to a note.
struct DraftReveal {
    anchor: Anchor,
    previous_file: Option<usize>,
    previous_projection: Option<RangeProjection>,
}

#[derive(Default)]
pub struct MatchGeometry {
    pub jump: Option<(Side, std::ops::Range<usize>)>,
    pub row: usize,
    pub start: Cell<Option<Point<Pixels>>>,
    pub bottom: Cell<Option<Pixels>>,
    pub last_row: usize,
    pub keep_visible: bool,
}

pub struct Viewer {
    workspaces: resume::Workspaces,
    pub state: State,
    pub review: Review,
    pub files: crate::snapshot::Workspace,
    file_destination: Option<FileDestination>,
    pub(crate) workspace: workspace::WorkspaceTransition,
    pub(crate) file_tabs: Entity<FileTabStrip>,
    pub(crate) group_tabs: Entity<FileTabStrip>,
    pub(crate) groups: groups::GroupView,
    pub(crate) group_dialog: Option<Rc<GroupDialog>>,
    pub(crate) group_confirm_focus: FocusHandle,
    pub(crate) group_cancel_focus: FocusHandle,
    pub(crate) popup_keys: PopupKeys,
    pub ui: Inputs,
    pub field_edits: HashMap<EntityId, crate::edit_menu::FieldEdits>,
    pub page: Page,
    pub colors: Palette,
    pub(crate) previews: crate::image_preview::Previews,
    pub(crate) hover: hover::HoverState,
    definition_jump: Option<definition::Jump>,
    preparing_file: std::sync::Weak<()>,
    pub(crate) server_notices: server_notices::ServerNotices,
    pub(crate) toasts: server_notices::Toasts,
    pub(crate) launcher: crate::launcher::Launcher,
    pub(crate) editors: Vec<crate::editor::Editor>,
    pub(crate) discover_editors: fn() -> Vec<crate::editor::Editor>,
    editor_scan: usize,
    pub(crate) editor_warning: Option<(PathBuf, usize)>,
    pub(crate) editor_confirm_focus: FocusHandle,
    pub(crate) editor_cancel_focus: FocusHandle,
    pub(crate) editor_request: usize,
    pub(crate) language_servers:
        HashMap<crate::lsp::LanguageAdapter, Entity<crate::lsp::install::Installation>>,
    pub(crate) open_swatches: Option<ColorEdit>,
    pub(crate) counts_open: bool,
    pub(crate) counts_focus: FocusHandle,
    pub(crate) counts_anchor: Rc<Cell<Bounds<Pixels>>>,
    pub color_pickers: [ColorPickerUi; 2],
    pub sidebar_slide: Slide,
    pub(crate) sidebar_icon: IconMotion,
    pub(crate) fold_icon: IconMotion,
    pub(crate) layout_slide: Slide,
    pub(crate) animation_switches: [SwitchMotion; 3],
    pub(crate) signs_slide: SwitchMotion,
    pub(crate) whitespace_slide: SwitchMotion,
    pub find_open: bool,
    pub diff_menu: Option<crate::interface::context_ui::DiffMenu>,
    pub(crate) folder_counts_slide: SwitchMotion,
    pub(crate) definitions_slide: SwitchMotion,
    pub(crate) recent_tabs_slide: SwitchMotion,
    pub sidebar_focus: FocusHandle,
    pub(crate) tree_focus: FocusHandle,
    pub notes_scroll: ScrollHandle,
    pub(crate) reveal_panel_edit: Option<u64>,
    pub resolved_slide: Slide,
    pub resolved_height: Pixels,
    pub(crate) note_revision: u64,
    pub note_transfers: HashMap<usize, Slide>,
    pub(crate) note_exits: Vec<NoteExit>,
    pub note_sizes: HashMap<(usize, bool), Size<Pixels>>,
    pub draft_height: Pixels,
    pub draft_row: Option<usize>,
    pub filter_scroll: ScrollHandle,
    pub(crate) filter_switch_focus: [FocusHandle; crate::store::PRESETS.len() + 1],
    pub tree_edge: crate::motion::ScrollEdge,
    pub(crate) reviewed_slide: SwitchMotion,
    pub(crate) preset_slides: [SwitchMotion; crate::store::PRESETS.len()],
    pub settings_edge: crate::motion::ScrollEdge,
    pub notes_edge: crate::motion::ScrollEdge,
    pub choices: crate::motion::ChoiceMotion,
    pub filters_open: bool,
    pub filters_slide: Slide,
    pub panel_slide: Slide,
    pub panel_content: Page,
    pub code_fonts: Vec<&'static str>,
    pub(crate) line_number_widths: LineNumberWidths,
    pub(crate) setting_triggers: [SettingTrigger; 4],
    pub(crate) settings_menu: Option<SettingsMenu>,
    pub(crate) layout_focus: ChoiceFocus,
    pub filter_content_height: Option<Pixels>,
    pub settings_scroll: ScrollHandle,
    pub sidebar_scroll: VirtualListScrollHandle,
    pub selection_drag: Option<crate::selection::SelectionDrag>,
    pub(crate) code_surface: crate::interface::selection_scroll::CodeSurface,
    pub selection_point: Rc<Cell<Option<Point<Pixels>>>>,
    pub(crate) pending_reveal: Option<DiffReveal>,
    pub copied: HashMap<Option<usize>, u64>,
    copy_sequence: u64,
    pub shown: Vec<usize>,
    counts: ReviewCounts,
    pub reviewed: HashSet<usize>,
    pub(crate) check_started: HashMap<usize, Instant>,
    pub blame_cache: crate::blame::BlameCache,
    pub blame: Option<crate::blame::SelectedLine>,
    pub note_file: Option<usize>,
    note_projection: Option<RangeProjection>,
    draft_reveal: Option<DraftReveal>,
    pub tree: FileTree,
    pub picker: Option<FilePicker>,
    picker_session: u64,
    pub(crate) integration: Option<Integration>,
    pub(crate) session: Option<ReviewSession>,
    pub(crate) review_load: Option<Arc<()>>,
    #[cfg(test)]
    pub(crate) review_checkout: Option<PathBuf>,
    window: AnyWindowHandle,
    review_paths: crate::navigation::ReviewPaths,
    pub shortcut_panel: Option<crate::shortcuts::ShortcutPanel>,
    pub branch_bounds: [Rc<Cell<Bounds<Pixels>>>; 4],
    pub segment_focus: [FocusHandle; 4],
    pub segment_motion: [Slide; 4],
    histories: revisions::Histories,
    branch_cache: revisions::BranchCache,
    pub rows: Vec<Row>,
    pub collapsed: HashSet<usize>,
    pub active_file: Option<usize>,
    pub(crate) document_layout: u64,
    pub(crate) filtered_layout: Option<u64>,
    pub(crate) workspace_activation: u64,
    pub(crate) mounted_revision: u64,
    agent_instance: u128,
    pub(crate) header_press: Option<(DocumentTarget, crate::image_preview::Location)>,
    pub(crate) search_index: Arc<Index>,
    pub(crate) syntax: highlighting::Highlighting,
    pub(crate) incoming: Option<loading::IncomingTree>,
    #[cfg(test)]
    pub(crate) comparison_gate: Option<async_channel::Receiver<()>>,
    #[cfg(test)]
    pub(crate) listing_gate: Option<async_channel::Receiver<()>>,
    #[cfg(test)]
    pub(crate) remote_check_gate: Option<async_channel::Receiver<()>>,
    #[cfg(test)]
    pub(crate) picker_gate: Option<async_channel::Receiver<()>>,
    #[cfg(test)]
    pub(crate) discovery_gate: Option<async_channel::Receiver<()>>,
    comparison_owner: Option<Arc<()>>,
    progress: Option<progress::LoadProgress>,
    pub(crate) search_generation: Arc<AtomicU64>,
    pub search_options: Options,
    #[cfg(test)]
    pub scroll_frames: Option<Vec<ListOffset>>,
    #[cfg(test)]
    pub file_frames: Option<Vec<Option<(crate::snapshot::TabId, ListOffset)>>>,
    #[cfg(test)]
    pub tree_frames: Option<Vec<(Option<usize>, Pixels)>>,
    #[cfg(test)]
    pub find_gate: Option<async_channel::Receiver<()>>,
    #[cfg(test)]
    pub highlight_gate: Option<async_channel::Receiver<()>>,
    pub(crate) search_pending: bool,
    pub search_error: Option<String>,
    pub find_slide: Slide,
    pub find_height: Cell<Pixels>,
    pub center_match: Option<Rc<MatchGeometry>>,
    search_projection: Option<RangeProjection>,
    pub hits: Results,
    pub hit: usize,
    pub scroll: ListState,
    pub resize_start: Option<(Pixels, Pixels)>,
    pub panel_focus: FocusHandle,
    pub notes_button_focus: FocusHandle,
    pub(crate) fold_focus: FocusHandle,
    pub titlebar: crate::titlebar::Titlebar,
    return_focus: Option<FocusHandle>,
    pub focus: FocusHandle,
    pub selected_diff: Option<usize>,
    pub selection: Option<(Pos, Pos)>,
    pub draft: Option<(Option<usize>, Note)>,
    pub anchors: Vec<Option<Anchor>>,
    pub note_index: NoteIndex,
    pub inline_draft: Option<Anchor>,
    pub error: String,
    pub filter_error: String,
    pub(crate) hidden_indentation: bool,
    filter_save: Option<Task<()>>,
    pub pending: Option<ComparisonRequest>,
    opened_at: Instant,
    saved_repo: PathBuf,
    generation: usize,
    _subscriptions: Vec<Subscription>,
    storage: crate::store::Storage,
}
pub(crate) struct Startup {
    data_dir: PathBuf,
    profile_root: Option<PathBuf>,
    loaded: crate::store::Profile,
    checkout: Option<PathBuf>,
    pub(crate) wait_for_cli: bool,
    integration: Option<Integration>,
}

fn startup_filter(state: &mut State) -> String {
    if let Err(e) = Filter::new(state) {
        state.include.clear();
        state.exclude.clear();
        return e.to_string();
    }
    String::new()
}

impl Startup {
    pub(crate) fn profile(
        root: PathBuf,
        checkout: Option<PathBuf>,
        config: crate::AppConfig,
    ) -> Self {
        let integration = config.integration;
        let provider = integration.as_ref().map(|i| i.provider.as_ref());
        let data_dir = crate::store::profile_directory(&root, provider);
        let loaded = crate::store::Profile::open(&data_dir, Some(&root), provider);
        // Keep existing language server installations available across editions.
        Self {
            data_dir,
            profile_root: Some(root),
            loaded,
            wait_for_cli: false,
            checkout,
            integration,
        }
    }

    #[cfg(test)]
    pub(crate) fn temporary(data_dir: PathBuf, integration: Option<Integration>) -> Self {
        Self {
            loaded: crate::store::Profile::open(
                &data_dir,
                None,
                integration.as_ref().map(|i| i.provider.as_ref()),
            ),
            profile_root: None,
            data_dir,
            checkout: None,
            wait_for_cli: false,
            integration,
        }
    }
}

impl Viewer {
    #[cfg(test)]
    pub fn new(data_dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::for_checkout(Startup::temporary(data_dir, None), window, cx)
    }
    pub fn for_checkout(startup: Startup, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let Startup {
            data_dir,
            profile_root,
            loaded,
            checkout,
            mut integration,
            wait_for_cli,
        } = startup;
        let crate::store::Profile {
            mut state,
            storage,
            warnings,
        } = loaded;
        if let Some(i) = &mut integration {
            state.shortcuts.enable(i.ui.command());
            i.ui.attach(
                ReviewHost {
                    viewer: cx.weak_entity(),
                    picker: None,
                },
                cx,
            );
        }
        let saved_repo = state.repo.clone();
        if let Some(checkout) = checkout {
            state.repo = checkout;
        }
        let code_fonts = crate::fonts::code_families(cx);
        if !code_fonts.contains(&state.code_font.as_str()) {
            state.code_font = crate::fonts::DEFAULT_CODE.into();
        }
        let mut input = |placeholder: &'static str, value: String| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            })
        };
        let ui = Inputs {
            quick: input("", String::new()),
            include: input(Inputs::INCLUDE_HINT, state.include.clone()),
            exclude: input(Inputs::EXCLUDE_HINT, state.exclude.clone()),
            commits: input("", String::new()),
            branches: input("", String::new()),
            find: cx.new(|cx| {
                InputState::new(window, cx)
                    .auto_grow(1, usize::MAX)
                    .placeholder("Find")
            }),
            note_scroll: ScrollHandle::new(),
            note: cx.new(|cx| {
                InputState::new(window, cx)
                    .auto_grow(1, usize::MAX)
                    .placeholder(Inputs::NOTE_HINT)
            }),
        };
        let filter_error = startup_filter(&mut state);
        let mut subscriptions = Vec::new();
        let mut field_edits = HashMap::new();
        for entity in [
            &ui.quick,
            &ui.find,
            &ui.note,
            &ui.include,
            &ui.exclude,
            &ui.branches,
            &ui.commits,
        ] {
            field_edits.insert(
                entity.entity_id(),
                crate::edit_menu::FieldEdits::new(entity.read(cx).text()),
            );
            subscriptions.push(cx.observe_in(entity, window, |v: &mut Self, field, w, cx| {
                if v.field_edits
                    .get_mut(&field.entity_id())
                    .is_some_and(|edits| edits.observe(&field, w, cx))
                {
                    cx.notify();
                }
            }));
            let focus = entity.read(cx).focus_handle(cx);
            subscriptions.push(cx.on_focus(&focus, window, |_, _, cx| cx.notify()));
            subscriptions.push(cx.on_blur(&focus, window, |_, _, cx| cx.notify()));
        }
        for (field, entity) in [
            (Field::Quick, &ui.quick),
            (Field::Find, &ui.find),
            (Field::Include, &ui.include),
            (Field::Exclude, &ui.exclude),
            (Field::Branches, &ui.branches),
            (Field::Commits, &ui.commits),
        ] {
            subscriptions.push(cx.subscribe_in(
                entity,
                window,
                move |this: &mut Self, input, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) && field == Field::Find {
                        this.step(1, cx);
                        return;
                    }
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let value = input.read(cx).value().to_string();
                    match field {
                        Field::Quick if this.group_dialog.is_some() => this.clear_group_error(),
                        Field::Quick => match this.picker.as_mut() {
                            Some(p) if p.kind == PickerKind::External => {
                                if this.review_load.is_some() {
                                    return;
                                }
                                p.review_error = external::link_error(
                                    this.integration.as_ref().expect("active integration"),
                                    &value,
                                );
                                p.requests.clear();
                                p.set_results(Vec::new());
                            }
                            Some(p) if p.kind == PickerKind::Files => this.match_picker(&value, cx),
                            _ => {}
                        },
                        Field::Find => {
                            this.search(&value, true, cx);
                        }
                        Field::Include | Field::Exclude => {
                            this.edit_filter(cx);
                        }
                        Field::Commits | Field::Branches => {
                            if matches!(
                                (field, this.picker.as_ref().map(|p| p.kind)),
                                (Field::Commits, Some(PickerKind::Commit(_)))
                                    | (Field::Branches, Some(PickerKind::Branch(_)))
                            ) {
                                this.match_picker(&value, cx);
                            }
                        }
                    }
                    cx.notify();
                },
            ));
        }
        let focus = cx.focus_handle();
        subscriptions.push(cx.on_blur(&focus, window, |v: &mut Self, _, cx| {
            if v.selection_drag.take().is_some() {
                cx.notify();
            }
        }));
        // GPUI reports an empty focus path when the focused control is unmounted.
        subscriptions.push(cx.on_focus_lost(window, |v: &mut Self, w, _| {
            if v.picker.is_none()
                && v.shortcut_panel.is_none()
                && v.diff_menu.is_none()
                && v.settings_menu.is_none()
                && v.group_dialog.is_none()
            {
                w.focus(&v.focus);
            }
        }));
        subscriptions.push(cx.observe_window_activation(window, |v: &mut Self, w, cx| {
            if !w.is_window_active() {
                v.selection_drag = None;
                v.finish_tab_cycle(cx);
            } else {
                v.refresh_editors(cx);
                if v.page == Page::Settings {
                    v.check_launcher(w.window_handle(), crate::launcher::Check::Refresh, cx);
                }
            }
            cx.notify();
        }));
        subscriptions.push(
            cx.observe_window_appearance(window, |this: &mut Self, w, cx| this.set_theme(w, cx)),
        );
        // Bounds observers also fire on window moves. Only a width change
        // should override an explicit request to reopen the sidebar.
        let mut width = window.viewport_size().width;
        subscriptions.push(
            cx.observe_window_bounds(window, move |v: &mut Self, w, cx| {
                if width != w.viewport_size().width {
                    width = w.viewport_size().width;
                    v.fit_workspace_inputs(w, cx);
                }
            }),
        );
        let system_dark = ThemeMode::from(window.appearance()).is_dark();
        let colors = Palette::with_colors(&state.theme, system_dark, state.interface_colors);
        let group_tabs = cx.new(|cx| FileTabStrip::new(colors, cx));
        subscriptions.push(cx.subscribe_in(&group_tabs, window, Self::on_group_tab));
        let file_tabs = cx.new(|cx| FileTabStrip::new(colors, cx));
        subscriptions.push(cx.subscribe_in(&file_tabs, window, Self::on_tab_event));
        let animation_switches = crate::store::Animation::ALL
            .map(|kind| SwitchMotion::new(*state.animations.preference(kind)));
        let whitespace_slide = SwitchMotion::new(state.show_whitespace);
        let signs_slide = SwitchMotion::new(state.show_line_signs);
        let folder_counts_slide = SwitchMotion::new(state.show_folder_line_counts);
        let definitions_slide = SwitchMotion::new(state.always_open_definitions_in_file_view);
        let recent_tabs_slide = SwitchMotion::new(state.cycle_recent_tabs);
        let reviewed_slide = SwitchMotion::new(state.show_reviewed);
        let preset_slides = state.presets.map(|hidden| SwitchMotion::new(!hidden));
        let tools_dir = profile_root.as_ref().unwrap_or(&data_dir);
        let language_servers = crate::lsp::LanguageAdapter::ALL
            .into_iter()
            .map(|adapter| {
                let server = crate::lsp::install::Installation::shared(tools_dir, adapter, cx);
                subscriptions.push(cx.observe(&server, move |v: &mut Self, _, cx| {
                    v.server_changed(adapter, cx)
                }));
                (adapter, server)
            })
            .collect();
        subscriptions.push(Self::observe_keyboard(window, cx));
        subscriptions.push(cx.on_release(|v: &mut Self, _| {
            v.flush_workspace();
        }));
        subscriptions.push(cx.on_app_quit(|v: &mut Self, _| {
            if v.filter_save.take().is_some() {
                v.save();
            }
            v.flush_workspace();
            v.storage.finish();
            v.hover.sessions.shutdown();
            async {}
        }));
        let mut this = Self {
            workspaces: Default::default(),
            server_notices: Default::default(),
            toasts: Default::default(),
            launcher: crate::launcher::Launcher::installed(),
            editors: Vec::new(),
            discover_editors: crate::editor::discover,
            editor_scan: 0,
            editor_warning: None,
            editor_confirm_focus: cx.focus_handle().tab_stop(true),
            editor_cancel_focus: cx.focus_handle().tab_stop(true),
            editor_request: 0,
            language_servers,
            definition_jump: None,
            preparing_file: Default::default(),
            previews: Default::default(),
            layout_slide: Slide::panel(state.split),
            line_number_widths: LineNumberWidths::new(&state.code_font, cx.text_system()),
            state,
            review: Review::default(),
            files: Default::default(),
            file_destination: None,
            workspace: Default::default(),
            file_tabs,
            group_tabs,
            groups: Default::default(),
            group_dialog: None,
            group_confirm_focus: cx.focus_handle().tab_stop(true),
            group_cancel_focus: cx.focus_handle().tab_stop(true),
            popup_keys: Default::default(),
            ui,
            field_edits,
            page: Page::Review,
            hover: Default::default(),
            colors,
            animation_switches,
            signs_slide,
            whitespace_slide,
            find_open: false,
            diff_menu: None,
            folder_counts_slide,
            definitions_slide,
            recent_tabs_slide,
            open_swatches: None,
            counts_open: false,
            counts_focus: cx.focus_handle().tab_stop(true),
            counts_anchor: Default::default(),
            color_pickers: std::array::from_fn(|_| ColorPickerUi {
                bounds: Default::default(),
                focus: cx.focus_handle().tab_stop(true),
                controls: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
                scroll: ScrollHandle::new(),
                motion: Default::default(),
                hue_motion: Default::default(),
            }),
            sidebar_slide: Slide::panel(true),
            sidebar_icon: Default::default(),
            fold_icon: Default::default(),
            sidebar_focus: cx.focus_handle(),
            tree_focus: cx.focus_handle().tab_stop(true),
            notes_scroll: ScrollHandle::new(),
            reveal_panel_edit: None,
            resolved_slide: Slide::filters(),
            resolved_height: px(0.),
            note_revision: 0,
            note_transfers: HashMap::new(),
            note_exits: Vec::new(),
            note_sizes: HashMap::new(),
            draft_height: px(0.),
            draft_row: None,
            filter_scroll: ScrollHandle::new(),
            filter_switch_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            tree_edge: Default::default(),
            reviewed_slide,
            preset_slides,
            settings_edge: Default::default(),
            notes_edge: Default::default(),
            choices: Default::default(),
            filters_open: false,
            filters_slide: Slide::filters(),
            panel_slide: Slide::panel(false),
            panel_content: Page::Notes,
            code_fonts,
            setting_triggers: std::array::from_fn(|_| SettingTrigger::new(cx)),
            settings_menu: None,
            layout_focus: ChoiceFocus::new(
                vec![cx.focus_handle(), cx.focus_handle()],
                Axis::Horizontal,
            ),
            filter_content_height: None,
            settings_scroll: ScrollHandle::new(),
            sidebar_scroll: VirtualListScrollHandle::new(),
            selection_drag: None,
            code_surface: Default::default(),
            selection_point: Default::default(),
            pending_reveal: None,
            copied: HashMap::new(),
            copy_sequence: 0,
            reviewed: HashSet::new(),
            check_started: HashMap::new(),
            blame_cache: Default::default(),
            blame: None,
            shown: vec![],
            counts: Default::default(),
            note_file: None,
            note_projection: None,
            draft_reveal: None,
            tree: FileTree::default(),
            picker: None,
            picker_session: 0,
            integration,
            session: None,
            review_load: None,
            #[cfg(test)]
            review_checkout: None,
            window: window.window_handle(),
            review_paths: Default::default(),
            shortcut_panel: None,
            branch_bounds: Default::default(),
            segment_focus: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            segment_motion: std::array::from_fn(|_| Slide::radius()),
            histories: Default::default(),
            branch_cache: Default::default(),
            rows: vec![],
            collapsed: HashSet::new(),
            active_file: None,
            document_layout: 0,
            filtered_layout: None,
            workspace_activation: 0,
            mounted_revision: 0,
            agent_instance: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            header_press: None,
            search_index: Default::default(),
            syntax: Default::default(),
            incoming: None,
            #[cfg(test)]
            comparison_gate: None,
            #[cfg(test)]
            listing_gate: None,
            #[cfg(test)]
            remote_check_gate: None,
            #[cfg(test)]
            picker_gate: None,
            #[cfg(test)]
            discovery_gate: None,
            comparison_owner: None,
            progress: None,
            search_generation: Default::default(),
            search_options: Default::default(),
            #[cfg(test)]
            scroll_frames: None,
            #[cfg(test)]
            file_frames: None,
            #[cfg(test)]
            tree_frames: None,
            #[cfg(test)]
            find_gate: None,
            #[cfg(test)]
            highlight_gate: None,
            search_pending: false,
            search_error: None,
            find_slide: Slide::short_panel(false),
            find_height: Cell::new(px(44.)),
            center_match: None,
            search_projection: None,
            hits: Default::default(),
            hit: 0,
            scroll: ListState::new(0, ListAlignment::Top, px(128.)),
            resize_start: None,
            panel_focus: cx.focus_handle(),
            notes_button_focus: cx.focus_handle().tab_stop(true),
            fold_focus: cx.focus_handle().tab_stop(true),
            titlebar: Default::default(),
            return_focus: None,
            focus,
            selected_diff: None,
            selection: None,
            draft: None,
            anchors: vec![],
            note_index: NoteIndex::default(),
            inline_draft: None,
            error: String::new(),
            filter_error,
            hidden_indentation: false,
            filter_save: None,
            pending: None,
            opened_at: Instant::now(),
            saved_repo,
            generation: 0,
            _subscriptions: subscriptions,
            storage,
        };
        for warning in warnings {
            if this.storage.durable() {
                this.warn_from(ToastOrigin::Background, warning, cx);
            } else {
                this.toasts.background_error(&warning);
            }
        }
        this.refresh_editors(cx);
        this.set_theme(window, cx);
        window.focus(&this.focus);
        if !wait_for_cli && !this.state.repo.as_os_str().is_empty() {
            this.resume_repository(this.state.repo.clone(), ToastOrigin::Background, cx);
        }
        this
    }
    pub fn set_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let show_focus = self.colors.show_focus;
        self.colors = Palette::with_colors(
            &self.state.theme,
            ThemeMode::from(window.appearance()).is_dark(),
            self.preview_colors(),
        );
        self.colors.show_focus = show_focus;
        let p = self.colors;
        Theme::change(
            if p.dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            Some(window),
            cx,
        );
        let t = Theme::global_mut(cx);
        t.font_size = self.state.zoom.px(16.);
        t.font_family = self.state.interface_font.family().into();
        t.mono_font_family = self.state.code_font.clone().into();
        t.background = rgb(p.panel).into();
        t.foreground = rgb(p.text).into();
        t.border = rgb(p.border).into();
        t.input = rgb(p.border).into();
        t.muted_foreground = rgb(p.dim).into();
        t.ring = rgb(p.focus_ring()).into();
        t.primary = rgb(p.accent_fill).into();
        t.primary_hover = rgb(p.action_colors(false).0).into();
        t.primary_active = rgb(p.action_colors(true).0).into();
        t.primary_foreground = rgb(p.on_accent).into();
        t.accent = rgb(p.tint).into();
        t.accent_foreground = rgb(p.accent).into();
        t.caret = rgb(p.accent).into();
        t.selection = rgb(p.text_selection()).into();
        t.popover = rgb(p.bg).into();
        t.popover_foreground = rgb(p.text).into();
        self.refresh_control_styles(cx);
    }

    pub(crate) fn set_focus_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.colors.show_focus != visible {
            self.colors.show_focus = visible;
            self.refresh_control_styles(cx);
        }
    }

    fn refresh_control_styles(&self, cx: &mut Context<Self>) {
        // Both tab strips are cached views with their own copies of the palette.
        let p = self.colors;
        self.file_tabs.update(cx, |tabs, cx| tabs.set_colors(p, cx));
        self.group_tabs
            .update(cx, |tabs, cx| tabs.set_colors(p, cx));
        cx.notify();
    }
    pub(crate) fn preview_colors(&self) -> InterfaceColors {
        let mut colors = self.state.interface_colors;
        if let Some(edit) = self.open_swatches {
            colors[edit.setting] = edit.choice;
        }
        colors
    }

    pub(crate) fn color_preview(&self, setting: ColorSetting, choice: ColorChoice) -> u32 {
        match (setting, choice) {
            (ColorSetting::Background, ColorChoice::Theme) => self.colors.theme_sidebar,
            _ => choice.seed(&self.state.theme, self.colors.dark),
        }
    }

    pub(crate) fn picker_swatch(&self, setting: ColorSetting, choice: ColorChoice) -> Swatch {
        match choice {
            ColorChoice::Hsl(swatch) => swatch.normalized(),
            _ => Swatch::nearest(self.color_preview(setting, choice)),
        }
    }

    pub(crate) fn toggle_swatches(
        &mut self,
        setting: ColorSetting,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.commit_swatches() == Some(setting) {
            w.focus(&self.color_pickers[setting as usize].focus);
        } else {
            let remembered = self.state.remembered_colors[setting];
            if self.state.interface_colors[setting] == ColorChoice::Theme
                && remembered != ColorChoice::Theme
            {
                self.select_color(setting, remembered, w, cx);
            }
            self.open_swatches = Some(ColorEdit {
                setting,
                choice: self.state.interface_colors[setting],
            });
            let picker = &mut self.color_pickers[setting as usize];
            picker.hue_motion = Default::default();
            picker.scroll.set_offset(Point::default());
            w.focus(&picker.controls[0]);
        }
        cx.notify();
    }

    pub(crate) fn preview_swatch(
        &mut self,
        swatch: Swatch,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.open_swatches else {
            return;
        };
        let choice = ColorChoice::Hsl(swatch);
        if edit.choice != choice {
            let previous = self.picker_swatch(edit.setting, edit.choice);
            let picker = &mut self.color_pickers[edit.setting as usize];
            picker.motion.select_at(
                edit.choice.label(),
                choice.label(),
                cx.background_executor().now(),
            );
            if previous.hue != swatch.hue {
                picker.hue_motion.select_at(
                    &Swatch::hue_label(previous.hue),
                    &Swatch::hue_label(swatch.hue),
                    cx.background_executor().now(),
                );
            }
            self.open_swatches = Some(ColorEdit { choice, ..edit });
            self.set_theme(w, cx);
        }
    }

    // Keep drafts out of State so unrelated saves during a drag cannot commit a preview.
    pub(crate) fn commit_swatches(&mut self) -> Option<ColorSetting> {
        let edit = self.open_swatches.take()?;
        if self.state.interface_colors[edit.setting] != edit.choice {
            self.state.interface_colors[edit.setting] = edit.choice;
            self.save();
        }
        Some(edit.setting)
    }

    pub(crate) fn cancel_swatches(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.open_swatches.take() {
            let picker = &mut self.color_pickers[edit.setting as usize];
            picker.motion.select_at(
                edit.choice.label(),
                self.state.interface_colors[edit.setting].label(),
                cx.background_executor().now(),
            );
            w.focus(&picker.focus);
            self.set_theme(w, cx);
        }
    }

    pub fn select_color(
        &mut self,
        setting: ColorSetting,
        choice: ColorChoice,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_swatches();
        let previous = &mut self.state.preferences.interface_colors[setting];
        if choice == ColorChoice::Theme && *previous != ColorChoice::Theme {
            self.state.preferences.remembered_colors[setting] = *previous;
        }
        self.color_pickers[setting as usize].motion.select_at(
            previous.label(),
            choice.label(),
            cx.background_executor().now(),
        );
        *previous = choice;
        self.set_theme(w, cx);
        self.save();
    }
    pub(crate) fn report_error(&mut self, message: String) {
        self.toasts.background_error(&message);
        self.error = message;
    }

    fn action_error(&mut self, message: String, cx: &Context<Self>) {
        self.toasts.show(
            ToastKind::Error,
            message.clone().into(),
            ToastOrigin::UserAction,
            cx.background_executor().now(),
        );
        self.error = message;
    }

    pub(crate) fn path_success(
        &mut self,
        message: impl Into<SharedString>,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.toasts.success(
            message.into(),
            SuccessTarget::File(path),
            cx.background_executor().now(),
        );
        cx.notify();
    }

    pub(crate) fn copy_commit_sha(&mut self, sha: SharedString, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(sha.to_string()));
        self.toasts.success(
            "Commit SHA copied".into(),
            SuccessTarget::Commit(sha),
            cx.background_executor().now(),
        );
        cx.notify();
    }

    pub(crate) fn prepare_restart(&mut self, cx: &mut Context<Self>) -> bool {
        if self.draft.is_some() {
            self.warn("Save or cancel your note before restarting.", cx);
            return false;
        }
        if !self.storage.durable() || self.persist().is_err() {
            self.warn("Could not save your review. Restart cancelled.", cx);
            return false;
        }
        self.filter_save.take();
        true
    }
    pub fn reload(&mut self, source: String, target: String, cx: &mut Context<Self>) {
        self.load_repository(source, target, ToastOrigin::UserAction, cx);
    }
    fn load_repository(
        &mut self,
        source: String,
        target: String,
        origin: ToastOrigin,
        cx: &mut Context<Self>,
    ) {
        self.reload_revisions(
            ComparisonRequest {
                source,
                target,
                pins: Default::default(),
                remote: Default::default(),
                fetch: None,
                trigger: LoadTrigger::Repository,
                origin,
            },
            cx,
        );
    }
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_with_budget(ToastOrigin::UserAction, external::LOAD_TIMEOUT, cx);
    }
    pub(crate) fn background_refresh(&mut self, cx: &mut Context<Self>) {
        self.refresh_with_budget(ToastOrigin::Background, external::LOAD_TIMEOUT, cx);
    }
    pub(crate) fn refresh_with_budget(
        &mut self,
        origin: ToastOrigin,
        external_budget: Duration,
        cx: &mut Context<Self>,
    ) {
        if self.state.repo.as_os_str().is_empty() {
            self.pick_repo(cx);
            return;
        }
        if self.pending.is_some() || self.review_load.is_some() {
            return;
        }
        if self.review.head.is_empty() && self.restore_failed() {
            self.retry_workspace(cx);
            return;
        }
        // Invalidate pending clicks even if the refresh keeps the same commits.
        self.note_revision += 1;
        self.branch_cache.invalidate();
        if let Some(session) = &self.session {
            self.refresh_external(session.target.clone(), origin, external_budget, cx);
            return;
        }
        self.reload_revisions(
            ComparisonRequest {
                source: self.review.source.clone(),
                target: self.review.target.clone(),
                pins: self.review.pins.clone(),
                remote: self.review.remote.clone(),
                fetch: None,
                trigger: LoadTrigger::Refresh,
                origin,
            },
            cx,
        );
    }
    pub fn revision_labels(&self, side: RefSide) -> (&str, Option<&str>) {
        let (name, pin) = self.selected_revision(side);
        let review = self
            .incoming
            .as_ref()
            .map_or(&self.review, |next| &next.review);
        if side.detached(review) && name == side.name(review) && pin.is_some() {
            return ("Detached", pin);
        }
        (name, pin)
    }
    fn selected_revision(&self, side: RefSide) -> (&str, Option<&str>) {
        if let Some(next) = &self.incoming {
            return (side.name(&next.review), side.pin(&next.review.pins));
        }
        if let Some(request) = &self.pending {
            let branch = match side {
                RefSide::Source => &request.source,
                RefSide::Target => &request.target,
            };
            if !branch.is_empty() || request.trigger == LoadTrigger::Repository {
                return (branch, side.pin(&request.pins));
            }
        }
        let pin = side.pin(self.display_pins());
        (side.name(&self.review), pin)
    }
    pub(crate) fn comparison_id(&self) -> usize {
        self.generation
    }
    pub fn is_loading(&self, trigger: LoadTrigger) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|request| request.trigger == trigger)
    }
    pub fn startup_elapsed(&self) -> Option<Duration> {
        (self.is_loading(LoadTrigger::Repository)
            || (self.review_load.is_some() && self.review.head.is_empty())
            || (self.files.enabled && self.files.opening_repository())
            || (self.pending.is_some()
                && (self.incoming.is_some()
                    || (self.review.head.is_empty() && !self.is_loading(LoadTrigger::Refresh)))))
        .then(|| self.opened_at.elapsed())
    }
    fn begin_comparison(&mut self, refresh: bool) {
        self.cancel_update_check();
        self.invalidate_document();
        self.file_destination = None;
        self.review_load = None;
        self.group_dialog = None;
        self.picker = None;
        for motion in &mut self.segment_motion {
            motion.set(false);
        }
        self.editor_warning = None;
        self.editor_request += 1;
        self.generation += 1;
        self.comparison_owner = None;
        self.clear_progress();
        self.incoming = None;
        self.syntax.pause();
        self.hover.deprecations.pause();
        self.hover.occurrences.clear();
        if !refresh {
            self.hover.cancel_preparation();
        }
        self.hover.reset();
        self.toasts.clear_definition();
        self.definition_jump = None;
    }

    fn reload_revisions(&mut self, request: ComparisonRequest, cx: &mut Context<Self>) {
        let origin = request.origin;
        if request.trigger == LoadTrigger::Repository {
            self.branch_cache = Default::default();
            self.opened_at = Instant::now();
            self.workspace.reset(self.mode());
        }
        self.begin_comparison(request.trigger == LoadTrigger::Refresh);
        let generation = self.generation;
        let token = Arc::downgrade(self.comparison_owner.insert(Arc::new(())));
        let mut op = crate::operation::Operation::new(token.clone(), Duration::MAX);
        if request.trigger != LoadTrigger::Repository {
            self.track_progress(&mut op, token, cx);
        }
        let clock = cx.background_executor().clone();
        let refs = self.branch_cache.latest_refs(&self.review, clock.now());
        let root = self.state.repo.clone();
        self.pending = Some(request.clone());
        self.error.clear();
        let refresh = request.trigger == LoadTrigger::Refresh;
        let position = refresh.then(|| refresh::Refresh::capture(self));
        let loaded = refresh.then(|| {
            (
                self.review.root.clone(),
                self.review.head.clone(),
                self.review.base.clone(),
            )
        });
        let tree_stage = if self.state.show_whitespace {
            loading::TreeStage::GitStats
        } else {
            loading::TreeStage::WhitespaceAnalyzed
        };
        #[cfg(test)]
        let gate = self.comparison_gate.take();
        let (send, metadata) = async_channel::bounded(1);
        cx.spawn(async move |this, cx| {
            if let Ok(preview) = metadata.recv().await {
                let _ = this.update(cx, |v, cx| {
                    if generation == v.generation && v.pending.is_some() {
                        v.publish_tree(preview, tree_stage, cx);
                    }
                });
            }
        })
        .detach();
        let work = cx.background_spawn(async move {
            let current = || op.current();
            let mut request = request;
            let tips = if request.trigger == LoadTrigger::Repository {
                Vec::new()
            } else {
                request.refresh_latest(&op, &root, &refs)?
            };
            let fetched = revisions::FetchedTips {
                tips,
                at: clock.now(),
            };
            op.begin_comparison()?;
            let mut review = git::compare_in(
                &op,
                git::Comparison {
                    mode: if request.trigger == LoadTrigger::Repository {
                        git::ComparisonMode::Auto
                    } else {
                        git::ComparisonMode::Reload
                    },
                    root: &root,
                    source: &request.source,
                    target: &request.target,
                    pins: request.pins,
                    remote: request.remote,
                    loaded: loaded
                        .as_ref()
                        .map(|(root, head, base)| (root.as_path(), head.as_str(), base.as_str())),
                },
                current,
                |review, files| {
                    if tree_stage == loading::TreeStage::GitStats {
                        let _ = send.try_send(review.tree_snapshot(files));
                    }
                },
            )?;
            anyhow::ensure!(current(), "Comparison cancelled");
            if tree_stage == loading::TreeStage::WhitespaceAnalyzed && !review.files.is_empty() {
                let _ = send.try_send(review.tree_snapshot(&review.files));
            }
            drop(send);
            #[cfg(test)]
            if let Some(gate) = gate {
                gate.recv()
                    .await
                    .map_err(|_| anyhow::anyhow!("Comparison interrupted"))?;
            }
            op.report("Indexing changes…");
            let index = Arc::new(
                Index::prepare(&mut review.files, current)
                    .ok_or_else(|| anyhow::anyhow!("Comparison cancelled"))?,
            );
            anyhow::ensure!(current(), "Comparison cancelled");
            let mapped = position
                .filter(|_| {
                    !loaded.as_ref().is_some_and(|(root, head, base)| {
                        root == &review.root && head == &review.head && base == &review.base
                    })
                })
                .map(|anchor| anchor.map(&review, &index, current));
            Ok::<_, anyhow::Error>((review, index, mapped, fetched))
        });
        let loading = self.storage.loading();
        let window = self.window;
        cx.spawn(async move |this, cx| {
            let _loading = loading;
            let result = work.await;
            let finish = |this: &mut Self, w: &mut Window, cx: &mut Context<Self>| {
                if generation != this.generation {
                    cx.background_spawn(async move { drop(result) }).detach();
                    return;
                }
                this.pending = None;
                this.comparison_owner = None;
                // A CLI request may already be loading during repository startup.
                if this.review_load.is_none() {
                    this.clear_progress();
                }
                match result {
                    Ok((review, index, mapped, fetched)) => {
                        let preserve = refresh
                            && review.root == this.review.root
                            && review.head == this.review.head
                            && review.base == this.review.base;
                        if preserve {
                            this.workspace.reset(this.mode());
                            // Commit contents are immutable. Keep the measured list and its folds.
                            this.review.refs = review.refs;
                            this.review.source_detached = review.source_detached;
                            this.review.target_detached = review.target_detached;
                            this.review.remote = review.remote;
                            this.review.pins = review.pins;
                            this.workspace_changed(cx);
                            this.review.default_branch = review.default_branch;
                            this.review.source_worktree = review.source_worktree;
                            this.review.source_checkout = review.source_checkout;
                            this.review.target_checkout = review.target_checkout;
                            this.review.source_commit = review.source_commit;
                            this.review.target_tip = review.target_tip;
                            this.schedule_histories(cx);
                            cx.background_spawn(async move { drop((review.files, index)) })
                                .detach();
                            this.schedule_highlights(cx);
                        } else {
                            let old = std::mem::replace(&mut this.search_index, index);
                            cx.background_spawn(async move { drop(old) }).detach();
                            this.session = None;
                            this.install_comparison(review, mapped, w, cx);
                        }
                        this.branch_cache.record_fetch(fetched);
                    }
                    Err(e) => {
                        if this.incoming.take().is_some() {
                            this.refresh_file_picker(cx);
                        }
                        this.schedule_highlights(cx);
                        match origin {
                            ToastOrigin::UserAction => this.action_error(format!("{e:#}"), cx),
                            ToastOrigin::Background => this.report_error(format!("{e:#}")),
                        }
                        if !this.review.root.as_os_str().is_empty()
                            && this.state.repo != this.review.root
                        {
                            this.state.repo = this.review.root.clone();
                            this.save();
                        }
                    }
                }
                cx.notify();
            };
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |view, cx| finish(view, w, cx));
            });
        })
        .detach();
        cx.notify();
    }
    fn install_comparison(
        &mut self,
        mut review: Review,
        mapped: Option<refresh::MappedRefresh>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Pending tab paths follow the same checkout as already-open tabs.
        // The listing generation guards against results from an older revision.
        if self.review.root != review.root {
            self.workspaces.tabs = None;
        }
        self.workspaces.failed = None;
        self.toasts.clear_restore_error();
        self.branch_cache.set_repo(&review.root);
        self.workspace.reset(self.mode());
        let same_branches = self.same_branches(&review);
        let mapped = mapped.filter(|_| self.review.root == review.root);
        let viewport = if let Some(mapped) = &mapped {
            if self.review.head != review.head {
                self.files.capture_positions(mapped.moved_tab.as_ref());
            }
            mapped.apply(self, &mut review, w, cx)
        } else {
            self.collapsed = refresh::default_collapsed(&review);
            None
        };
        let file_selection = (self.selection, self.selected_diff);
        self.files.diff_selection = Default::default();
        self.mounted_revision += 1;
        if !self.files.enabled
            || (self.review.head != review.head || self.review.root != review.root)
        {
            self.blame = None;
            self.blame_cache.reset_view();
        }
        if let Err(e) = self
            .storage
            .activate(&mut self.state, &review, self.session.as_ref())
        {
            self.review_failure(e);
        }
        self.reviewed = self.state.reviewed.matching(&review);
        self.check_started.clear();
        self.hover.accept_revision(&review);
        self.previews.reset(&self.review, &review);
        let previous = std::mem::replace(&mut self.review, review);
        let groups_changed = self.load_groups(cx);
        let tables = self.syntax.reset(self.review.files.len());
        cx.background_spawn(async move { drop((previous, tables)) })
            .detach();
        self.schedule_histories(cx);
        self.reset_note_layout();
        self.state.repo = self.review.root.clone();
        self.selected_diff = None;
        self.selection = None;
        self.selection_drag = None;
        self.selection_point.set(None);
        self.pending_reveal = None;
        self.reset_reveals();
        self.active_file = None;
        if self.files.enabled {
            (self.selection, self.selected_diff) = file_selection;
        }
        self.rows.clear();
        self.sync_snapshot(cx);
        self.anchors();
        if let Some(mapped) = &mapped {
            self.refresh_note_draft(Some(mapped));
        } else {
            self.draft = None;
            self.inline_draft = None;
        }
        let selected = self.incoming.as_ref().and_then(|tree| tree.selected);
        if selected.is_none()
            && let Some(position) = &viewport
        {
            self.reveal_viewport(position);
        }
        if let Some(next) = self.incoming.take() {
            self.install_tree(next, cx);
        } else {
            if !same_branches {
                self.tree = FileTree::default();
            }
            self.review_paths = loading::review_paths(&self.review);
            self.refilter_for(FilterChange::NewComparison, cx);
        }
        if let Some(file) =
            selected.filter(|file| !self.files.enabled && self.shown.binary_search(file).is_ok())
        {
            self.jump_from(file, None, SelectionOrigin::TreeClick, cx);
        } else if let (Some(mapped), Some(position)) = (mapped, viewport) {
            self.restore_viewport(&mapped, position);
        } else {
            self.scroll.scroll_to(ListOffset::default());
            self.active_file = self.shown.first().copied();
        }
        self.workspace_changed(cx);
        if groups_changed {
            self.save_review(crate::store::Change::ReconciledGroups);
        }
        if self.saved_repo != self.state.repo {
            self.save();
        }
    }
    pub fn anchors(&mut self) {
        // Reindexing includes imports, which can replace notes without changing the count.
        self.note_revision += 1;
        self.anchors = self
            .state
            .notes
            .iter()
            .map(|n| {
                if n.belongs(&self.review, self.session.as_ref()) {
                    n.locate(&self.review)
                } else {
                    None
                }
            })
            .collect();
        self.note_index = NoteIndex::build(&self.review, &self.state.notes, &self.anchors);
    }
    fn edit_filter(&mut self, cx: &mut Context<Self>) {
        let include = self.ui.include.read(cx).value();
        let exclude = self.ui.exclude.read(cx).value();
        match Filter::patterns(&include, &exclude, self.state.presets) {
            Err(e) => self.filter_error = e.to_string(),
            Ok(filter) => {
                self.filter_error.clear();
                self.state.include = include.to_string();
                self.state.exclude = exclude.to_string();
                self.apply_filter(filter, FilterChange::Preferences, cx);
                let delay = cx.background_executor().timer(Duration::from_millis(250));
                self.filter_save = Some(cx.spawn(async move |view, cx| {
                    delay.await;
                    let _ = view.update(cx, |v, cx| {
                        v.filter_save = None;
                        v.save();
                        cx.notify();
                    });
                }));
            }
        }
    }
    pub fn refilter(&mut self, cx: &mut Context<Self>) {
        self.refilter_for(FilterChange::Preferences, cx);
    }
    fn refilter_for(&mut self, change: FilterChange, cx: &mut Context<Self>) {
        match Filter::new(&self.state) {
            Ok(filter) => self.apply_filter(filter, change, cx),
            Err(e) => {
                self.filter_error = e.to_string();
                cx.notify();
            }
        }
    }
    fn reset_reveals(&mut self) {
        self.note_file = None;
        self.note_projection = None;
        self.draft_reveal = None;
        self.search_projection = None;
    }
    fn apply_filter(&mut self, filter: Filter, change: FilterChange, cx: &mut Context<Self>) {
        self.reset_reveals();
        self.filter_incoming(&filter);
        let result = loading::filtered_files(
            &self.review,
            &self.reviewed,
            &self.state,
            &filter,
            &self.groups.filter,
        );
        self.shown = result.shown;
        self.hidden_indentation = result.hidden_indentation;
        self.counts = result.counts;
        if !self.files.enabled {
            self.selected_diff = None;
            self.selection = None;
            self.selection_drag = None;
        }
        if self.shown.is_empty() {
            if !self.files.enabled {
                self.blame_cache.reset_view();
            }
            self.active_file = None;
        }
        self.refresh_file_picker(cx);
        if !self.files.enabled
            && self
                .blame
                .as_ref()
                .is_some_and(|b| !self.shown.contains(&b.file))
        {
            self.blame = None;
        }
        self.update_sidebar();
        self.display_filtered(change, cx);
    }

    fn display_filtered(&mut self, change: FilterChange, cx: &mut Context<Self>) {
        let preserve_tree_scroll = matches!(change, FilterChange::Preferences);
        self.sync_draft_reveal(change);
        if let Some(Anchor::Lines(file, first, last)) = self.visible_inline_draft() {
            self.reveal_original(file, first..last + 1);
        }
        self.rebuild();
        self.queue_highlights(cx);
        if !self.files.enabled {
            self.search(&self.ui.find.read(cx).value(), false, cx);
        }
        if preserve_tree_scroll {
            self.tree.follow(None);
            self.filtered_layout = Some(self.document_layout);
        }
        cx.notify()
    }
    pub fn toggle_whitespace(&mut self, cx: &mut Context<Self>) {
        self.state.show_whitespace = !self.state.show_whitespace;
        self.whitespace_slide
            .set_at(self.state.show_whitespace, cx.background_executor().now());
        self.refilter(cx);
        self.save();
    }
    pub fn toggle_reviewed(&mut self, file: usize, cx: &mut Context<Self>) {
        let checked = self.reviewed.insert(file);
        if checked && self.state.show_reviewed {
            self.check_started
                .insert(file, cx.background_executor().now());
        } else {
            self.check_started.remove(&file);
        }
        if !checked {
            self.reviewed.remove(&file);
        }
        self.state.reviewed.set(&self.review, file, checked);
        if !self.state.show_reviewed {
            self.refilter(cx);
        }
        self.save_review(crate::store::Change::Check(crate::store::path_key(
            &self.review.files[file].path,
        )));
        cx.notify();
    }

    fn update_sidebar(&mut self) {
        self.tree.show_whitespace = self.state.show_whitespace;
        self.tree.set_zoom(self.state.zoom);
        self.tree
            .update(&self.review.files, &self.shown, self.note_file);
    }

    pub(crate) fn reveal_in_tree(&mut self, fi: usize) {
        self.tree.reveal(fi, &self.review.files[fi].path);
    }

    fn displays_diff_file(&self, file: usize) -> bool {
        self.note_file == Some(file) || self.shown.binary_search(&file).is_ok()
    }

    pub(crate) fn sync_active_file(&mut self, file: usize, cx: &mut Context<Self>) -> bool {
        if self.files.enabled || self.active_file == Some(file) || !self.displays_diff_file(file) {
            return false;
        }
        self.active_file = Some(file);
        self.schedule_highlights(cx);
        cx.notify();
        true
    }
    fn new_picker(&mut self, focus: Option<FocusHandle>) -> FilePicker {
        self.picker_session += 1;
        let mut picker = FilePicker::new(focus);
        picker.version.session = self.picker_session;
        picker
    }

    pub fn open_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.is_loading(LoadTrigger::Repository) && !self.incoming_tree_ready(self.mode()) {
            return;
        }
        self.cancel_definition();
        self.dismiss_diff_menu(w, cx);
        self.dismiss_settings_menu(w, cx);
        self.commit_swatches();
        if self
            .picker
            .as_ref()
            .is_some_and(|p| p.kind != PickerKind::Files)
        {
            self.dismiss_picker(w, cx);
        }
        if self.picker.is_none() {
            self.picker = Some(self.new_picker(w.focused(cx)));
            self.match_picker("", cx);
            self.set_field(self.ui.quick.clone(), "", w, cx);
        }
        self.ui.quick.update(cx, |s, cx| s.focus(w, cx));
        cx.notify();
    }
    pub fn dismiss_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.review_busy() {
            return;
        }
        if let Some(picker) = self.picker.take() {
            if let Some(segment) = picker.kind.segment() {
                self.segment_motion[segment].set(false);
            }
            w.focus(picker.return_focus.as_ref().unwrap_or(&self.focus));
            cx.notify();
        }
    }
    pub fn choose_file(&mut self, fi: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_picker(w, cx);
        if self.page != Page::Review {
            self.close_panel(w, cx);
        }
        w.focus(&self.focus);
        if self.files.enabled {
            if let Some(entry) = self.sidebar_snapshot().entries().get(fi) {
                self.open_snapshot_file(
                    &entry.path.clone(),
                    crate::snapshot::OpenMode::Permanent,
                    cx,
                );
            }
        } else {
            self.select_tree_file(fi, SelectionOrigin::Navigation, cx);
        }
    }
    pub(crate) fn projection(&self, file: usize) -> Option<&crate::whitespace::WhitespaceDiff> {
        if self.state.show_whitespace {
            return None;
        }
        let projection = self
            .search_projection
            .iter()
            .chain(self.note_projection.iter())
            .find(|p| p.file == file);
        match projection {
            Some(p) => p.diff.as_ref(),
            None => self.review.files[file].compact.as_ref(),
        }
    }
    fn matches_diff_line(&self, pos: Pos) -> impl Fn(&Row) -> bool {
        // Only raw unified rows store the source in the first slot. Whitespace
        // alignment can reuse that ID on the base side of a different row.
        let Pos {
            file, line, side, ..
        } = pos;
        let raw_unified = self.projection(file).is_none()
            && (!self.state.split || self.review.files[file].whole());
        move |&row| match row {
            Row::Code(f, left, right) if f == file => {
                let cell = if raw_unified || side == Side::Base {
                    left
                } else {
                    right
                };
                cell == Some(line)
            }
            _ => false,
        }
    }

    pub(crate) fn is_jump_cell(&self, row: usize, pos: Pos) -> bool {
        if self.files.enabled {
            row == pos.line
        } else {
            self.rows.get(row).is_some_and(self.matches_diff_line(pos))
        }
    }

    fn gaps_mut(&mut self, file: usize) -> &mut Vec<git::ContextGap> {
        let f = &mut self.review.files[file];
        let projection = self
            .search_projection
            .iter_mut()
            .chain(self.note_projection.iter_mut())
            .find(|p| p.file == file);
        let diff = if self.state.show_whitespace {
            None
        } else {
            match projection {
                Some(p) => p.diff.as_mut(),
                None => f.compact.as_mut(),
            }
        };
        diff.map_or(&mut f.gaps, |d| &mut d.gaps)
    }
    fn reveal_original(&mut self, file: usize, range: std::ops::Range<usize>) -> bool {
        let range = match self.projection(file) {
            Some(diff) => diff.positions(range),
            None => range,
        };
        let mut changed = self.previews.show_text(file);
        if !range.is_empty() {
            for gap in self.gaps_mut(file) {
                changed |= gap.reveal_range(range.clone());
            }
        }
        changed
    }
    fn projects_note(&self, anchor: Anchor) -> bool {
        let Anchor::Lines(file, first, last) = anchor else {
            return false;
        };
        self.note_projection.as_ref().is_some_and(|projection| {
            projection.file == file && projection.range == (first..last + 1)
        })
    }
    fn note_projection_for(&self, anchor: Anchor, side: Side) -> Option<RangeProjection> {
        let Anchor::Lines(file, first, last) = anchor else {
            return None;
        };
        let range = first..last + 1;
        let f = &self.review.files[file];
        if !self.state.show_whitespace
            && f.compact
                .as_ref()
                .is_some_and(|d| d.original_range_needed(range.clone(), side, &f.lines))
        {
            let diff =
                crate::whitespace::WhitespaceDiff::with_reveal(f, std::slice::from_ref(&range))
                    .unwrap_or_default();
            return Some(RangeProjection { file, range, diff });
        }
        None
    }
    fn update_note_projection(&mut self, anchor: Anchor, side: Side) -> bool {
        if self.projects_note(anchor) {
            return false;
        }
        let projection = self.note_projection_for(anchor, side);
        if self.note_projection.is_none() && projection.is_none() {
            return false;
        }
        self.replace_note_projection(projection);
        true
    }
    fn replace_note_projection(
        &mut self,
        projection: Option<RangeProjection>,
    ) -> Option<RangeProjection> {
        let previous = std::mem::replace(&mut self.note_projection, projection);
        // Find merges its range with the note range only when both use the same file.
        if let Some(search) = &self.search_projection
            && previous
                .iter()
                .chain(&self.note_projection)
                .any(|p| p.file == search.file)
        {
            self.refresh_search_projection();
        }
        previous
    }
    fn append_file_rows(&self, file: usize, rows: &mut Vec<Row>) {
        let f = &self.review.files[file];
        rows.push(Row::Header(file));
        if self.collapsed.contains(&file) {
            return;
        }
        if self.previews.showing(file) {
            rows.push(Row::Image(file));
            rows.push(Row::End(file));
            return;
        }
        let projection = self.projection(file);
        if projection.map_or(f.lines.is_empty(), |d| d.unified.is_empty()) {
            rows.push(Row::Info(file));
        } else {
            let gaps = projection.map_or(f.gaps.as_slice(), |d| &d.gaps);
            let mut hidden = gaps
                .iter()
                .enumerate()
                .filter(|(_, g)| !g.hidden.is_empty())
                .peekable();
            let mut append = |(position, (a, b)): (usize, crate::whitespace::Cells)| {
                while hidden.peek().is_some_and(|(_, g)| g.hidden.end <= position) {
                    hidden.next();
                }
                if let Some(&(id, gap)) = hidden.peek()
                    && gap.hidden.contains(&position)
                {
                    if position == gap.hidden.start {
                        rows.push(Row::Gap(file, id));
                    }
                } else if projection.is_some()
                    || gaps.is_empty()
                    || f.lines[position].kind != Kind::Hunk
                {
                    rows.push(Row::Code(file, a, b));
                }
            };
            match (projection, self.state.split && !f.whole()) {
                (Some(diff), true) => diff.split.iter().copied().for_each(append),
                (Some(diff), false) => diff.unified.iter().copied().enumerate().for_each(append),
                (None, true) => {
                    for &(a, b) in &f.paired {
                        append((a.or(b).unwrap(), (a, b)));
                    }
                }
                (None, false) => {
                    for i in 0..f.lines.len() {
                        append((i, (Some(i), None)));
                    }
                }
            }
        }
        rows.push(Row::End(file));
    }
    fn clear_hidden_diff_selection(&mut self) {
        let hidden = |file| !self.displays_diff_file(file);
        if self.files.enabled {
            let saved = self.files.diff_selection;
            if saved.whole.is_some_and(hidden) || saved.range.is_some_and(|(a, _)| hidden(a.file)) {
                self.files.diff_selection = Default::default();
            }
        } else if self.selected_diff.is_some_and(hidden)
            || self.selection.is_some_and(|(a, _)| hidden(a.file))
        {
            self.selected_diff = None;
            self.selection = None;
        }
    }

    pub fn rebuild(&mut self) {
        self.clear_hidden_diff_selection();
        self.update_rows(None);
    }

    fn rebuild_file(&mut self, file: usize) {
        self.update_rows(Some(file));
    }

    fn update_rows(&mut self, changed_file: Option<usize>) {
        self.cancel_definition();
        self.invalidate_document();
        self.hover.reset();
        if !self.files.enabled {
            self.center_match = None;
        }
        let top = self.scroll.logical_scroll_top();
        // A deleted or saved note changes row identities. Preserve the adjacent
        // code position when the top visible row belongs to a comment.
        let mut offset = top.offset_in_item;
        let mut anchor = self.rows.get(top.item_ix).copied();
        if matches!(anchor, Some(Row::Note(..) | Row::Draft(_))) {
            anchor = self.rows[..top.item_ix]
                .iter()
                .rev()
                .copied()
                .find(|row| matches!(row, Row::Code(..) | Row::Header(_)));
            offset = px(0.);
        }
        self.pending_reveal = None;
        let range = changed_file.map(|file| {
            self.rows.partition_point(|r| r.file() < file)
                ..self.rows.partition_point(|r| r.file() <= file)
        });
        let mut rows = Vec::new();
        if let Some(file) = changed_file {
            if self.displays_diff_file(file) {
                self.append_file_rows(file, &mut rows);
            }
        } else {
            rows = std::mem::take(&mut self.rows);
            rows.clear();
            for &file in crate::navigation::displayed_files(&self.shown, self.note_file).iter() {
                self.append_file_rows(file, &mut rows);
            }
        }
        self.note_index.add_rows(
            &mut rows,
            self.inline_draft
                .zip(self.draft.as_ref())
                .map(|(anchor, (i, _))| (anchor, *i)),
        );
        if let Some(range) = range {
            self.scroll.splice(range.clone(), rows.len());
            self.rows.splice(range, rows);
            // GPUI preserves the logical offset outside of the replaced range.
            if anchor.is_some_and(|a| Some(a.file()) != changed_file) && self.inline_draft.is_none()
            {
                return;
            }
        } else {
            self.rows = rows;
            self.scroll.reset(self.rows.len());
        }
        self.draft_row = self.inline_draft.and_then(|anchor| {
            self.rows
                .iter()
                .position(|r| *r == Row::Draft(anchor.file()))
        });
        if let Some(anchor) = anchor {
            let ix = self
                .rows
                .iter()
                .position(|row| match (anchor, *row) {
                    (Row::Code(fi, a, b), Row::Code(f, l, r)) => {
                        fi == f && a.into_iter().chain(b).any(|n| l == Some(n) || r == Some(n))
                    }
                    (a, b) => a == b,
                })
                .or_else(|| {
                    self.rows
                        .iter()
                        .position(|r| *r == Row::Header(anchor.file()))
                })
                .or_else(|| self.rows.iter().position(|row| row.file() > anchor.file()))
                .or_else(|| self.rows.len().checked_sub(1));
            if let Some(item_ix) = ix {
                self.scroll.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: offset,
                });
            }
        }
    }
    pub fn go_to_note(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.cancel_definition();
        let Some(anchor) = self.anchors.get(index).copied().flatten() else {
            return;
        };
        let file = anchor.file();
        self.center_match = None;
        let switched = self.follow_note_group(file, cx);
        // Explicit navigation takes ownership even when the draft already revealed this file.
        self.draft_reveal = None;
        let previous = self.note_file.replace(file);
        self.queue_highlights(cx);
        let file_set_changed = previous != Some(file)
            && (!self.shown.contains(&file) || previous.is_some_and(|i| !self.shown.contains(&i)));
        if previous != Some(file) {
            self.update_sidebar();
        }
        let mut expanded = self.collapsed.remove(&file);
        let projection_changed = self.update_note_projection(anchor, self.state.notes[index].side);
        if let Anchor::Lines(_, first, last) = anchor {
            expanded |= self.reveal_original(file, first..last + 1);
        }
        expanded |= projection_changed;
        if file_set_changed || expanded {
            self.rebuild();
        }
        if file_set_changed || projection_changed {
            self.search(&self.ui.find.read(cx).value(), false, cx);
        }
        if !self.dock_panel(w) {
            self.close_panel(w, cx);
        }
        self.active_file = Some(file);
        self.reveal_in_tree(file);
        self.pending_reveal = self.note_row(index, anchor).map(|row| {
            if switched || matches!(self.rows[row], Row::Note(..)) {
                DiffReveal::Note(row)
            } else {
                DiffReveal::Visible(row)
            }
        });
        cx.notify();
    }
    #[cfg(test)]
    pub fn jump(&mut self, fi: usize, li: Option<usize>, cx: &mut Context<Self>) {
        self.jump_from(fi, li, SelectionOrigin::Navigation, cx)
    }
    pub(crate) fn jump_from(
        &mut self,
        fi: usize,
        li: Option<usize>,
        origin: SelectionOrigin,
        cx: &mut Context<Self>,
    ) {
        self.cancel_definition();
        self.center_match = None;
        if !self.displays_diff_file(fi) {
            self.warn("This file is hidden by the active filters.", cx);
            return;
        }
        self.hover.occurrences.clear();
        self.active_file = Some(fi);
        match origin {
            SelectionOrigin::Navigation => self.reveal_in_tree(fi),
            SelectionOrigin::TreeClick => self.tree.follow(None),
        }
        let revealed = li.is_some_and(|line| self.reveal_original(fi, line..line + 1));
        if self.collapsed.remove(&fi) || revealed {
            self.rebuild_file(fi)
        }
        let index = self.rows.iter().position(|&row| match li {
            Some(line) => row.contains_line(fi, line),
            None => row == Row::Header(fi),
        });
        self.pending_reveal = index.filter(|_| li.is_some()).map(DiffReveal::Visible);
        if let Some(ix) = index {
            self.scroll.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: px(0.),
            });
        }
        cx.notify()
    }
    pub(crate) fn has_hidden_lines(&self, file: usize) -> bool {
        !self.previews.showing(file)
            && self
                .projection(file)
                .map_or(&self.review.files[file].gaps, |diff| &diff.gaps)
                .iter()
                .any(|gap| !gap.hidden.is_empty())
    }

    pub(crate) fn reveal_all_lines(&mut self, file: usize, cx: &mut Context<Self>) {
        if !self.has_hidden_lines(file) {
            return;
        }
        self.collapsed.remove(&file);
        let top = self.scroll.logical_scroll_top();
        let first = match self.rows.get(top.item_ix).copied() {
            Some(Row::Gap(f, id)) if f == file => Some(self.gaps_mut(file)[id].hidden.start),
            _ => None,
        };
        for gap in self.gaps_mut(file) {
            gap.reveal_range(gap.hidden.clone());
        }
        self.rebuild_after_expansion(file, first);
        cx.notify();
    }

    pub fn expand_gap(
        &mut self,
        fi: usize,
        id: usize,
        from: git::RevealFrom,
        cx: &mut Context<Self>,
    ) {
        let top = self.scroll.logical_scroll_top();
        let at_gap = self.rows.get(top.item_ix) == Some(&Row::Gap(fi, id));
        let Some(gap) = self.gaps_mut(fi).get_mut(id) else {
            return;
        };
        if gap.hidden.is_empty() {
            return;
        }
        let first = gap.hidden.start;
        gap.expand(from);
        let keep_first =
            at_gap && (gap.hidden.is_empty() || matches!(from, git::RevealFrom::Above));
        self.rebuild_after_expansion(fi, keep_first.then_some(first));
        cx.notify();
    }

    fn rebuild_after_expansion(&mut self, file: usize, first: Option<usize>) {
        let top = self.scroll.logical_scroll_top();
        self.rebuild_file(file);
        let Some(first) = first else { return };
        let first = self
            .projection(file)
            .and_then(|d| d.unified[first].0.or(d.unified[first].1))
            .unwrap_or(first);
        if let Some(ix) = self.rows.iter().position(
            |r| matches!(r, Row::Code(f, a, b) if *f == file && (*a == Some(first) || *b == Some(first))),
        ) {
            self.scroll.scroll_to(ListOffset {
                item_ix: ix,
                offset_in_item: top.offset_in_item,
            });
        }
    }
    pub(crate) fn can_preview_svg(&self, file: usize) -> bool {
        !matches!(self.inline_draft, Some(Anchor::Lines(fi, ..)) if fi == file)
    }
    pub(crate) fn set_svg_mode(&mut self, file: usize, preview: bool, cx: &mut Context<Self>) {
        if preview && !self.can_preview_svg(file) {
            return;
        }
        let changed = if preview {
            self.previews.show_preview(file)
        } else {
            self.previews.show_text(file)
        };
        if changed {
            if self.selection.is_some_and(|(a, _)| a.file == file)
                || self.selected_diff == Some(file)
            {
                self.selection = None;
                self.selected_diff = None;
                self.selection_drag = None;
                self.selection_point.set(None);
            }
            self.rebuild_file(file);
            cx.notify();
        }
    }
    pub fn toggle_file(&mut self, i: usize) {
        if !self.collapsed.remove(&i) {
            self.collapsed.insert(i);
        }
        self.rebuild_file(i)
    }
    pub fn switch_layout(&mut self, split: bool, cx: &mut Context<Self>) {
        if self.state.animations.workspace {
            self.layout_slide
                .set_at(split, cx.background_executor().now());
        } else {
            self.layout_slide = Slide::panel(split);
        }
        self.state.split = split;
        self.rebuild();
        self.save();
        cx.notify()
    }
    pub fn clamp_sidebar(requested: Pixels, width: Pixels) -> Pixels {
        let minimum = px(MIN_SIDEBAR_WIDTH);
        requested.clamp(
            minimum,
            (width - px(DOCUMENT_SPACE)).clamp(minimum, px(540.)),
        )
    }
    pub fn sidebar_size(&self, width: Pixels) -> Pixels {
        Self::clamp_sidebar(
            px(self.state.sidebar_width),
            width / self.state.zoom.factor(),
        ) * self.state.zoom.factor()
    }
    pub(crate) fn sidebar_resizable(&self, width: Pixels) -> bool {
        width > self.state.zoom.px(MIN_SIDEBAR_WIDTH + DOCUMENT_SPACE)
    }
    pub(crate) fn minimum_document_width(&self, width: Pixels) -> Pixels {
        let zoom = self.state.zoom;
        zoom.px(MIN_DOCUMENT_WIDTH)
            .min((width - zoom.px(2. * PANE_GAP)).max(px(0.)))
    }
    pub(crate) fn space_beside_sidebar(&self, width: Pixels) -> Pixels {
        width - self.sidebar_size(width) - self.state.zoom.px(2. * PANE_GAP)
    }
    fn fit_workspace_inputs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar_slide.is_open() {
            return;
        }
        let width = w.viewport_size().width;
        let visible = self.space_beside_sidebar(width);
        let find_clipped = self.find_open && visible < self.find_space_required(w);
        let draft_clipped = !self.files.enabled
            && self
                .inline_draft_layout(visible.max(self.minimum_document_width(width)))
                .is_some_and(|draft| draft.span.end > visible);
        if find_clipped || draft_clipped {
            self.toggle_sidebar(w, cx);
        }
    }
    pub fn dock_panel(&self, w: &Window) -> bool {
        let width = w.viewport_size().width;
        let left = if self.sidebar_slide.is_open() {
            self.sidebar_size(width) + self.state.zoom.px(PANE_GAP)
        } else {
            self.state.zoom.px(PANE_GAP)
        };
        width - left - self.state.zoom.px(SUPPORT_WIDTH + 2. * PANE_GAP) >= self.state.zoom.px(560.)
    }
    pub fn change_zoom(&mut self, step: i32, w: &mut Window, cx: &mut Context<Self>) {
        let zoom = self.state.zoom.stepped(step);
        if zoom == self.state.zoom {
            return;
        }
        self.state.zoom = zoom;
        self.apply_zoom(w, cx);
        self.save();
    }
    fn apply_zoom(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let zoom = self.state.zoom;
        Theme::global_mut(cx).font_size = zoom.px(16.);
        w.set_rem_size(zoom.px(16.));
        self.tree.show_whitespace = self.state.show_whitespace;
        self.tree.set_zoom(zoom);
        if let Some(next) = &mut self.incoming {
            next.tree.set_zoom(zoom);
            if let Some(files) = &mut next.snapshot {
                files.tree.set_zoom(zoom);
            }
        }
        self.files.tree.set_zoom(zoom);
        self.reveal_active_tab(cx);
        for tab in &self.files.tabs {
            let offset = tab.scroll.logical_scroll_top();
            tab.scroll.reset(tab.scroll.item_count());
            tab.scroll.scroll_to(offset);
        }
        self.filter_content_height = None;
        self.selection_point.set(None);
        self.fit_workspace_inputs(w, cx);
        self.rebuild();
        w.refresh();
        cx.notify();
    }
    pub fn select_interface_font(
        &mut self,
        font: crate::fonts::InterfaceFont,
        cx: &mut Context<Self>,
    ) {
        self.state.interface_font = font;
        Theme::global_mut(cx).font_family = font.family().into();
        self.reveal_active_tab(cx);
        self.rebuild();
        self.save();
        cx.notify();
    }
    pub fn select_font(&mut self, name: &'static str, cx: &mut Context<Self>) {
        self.state.code_font = name.into();
        self.line_number_widths = LineNumberWidths::new(name, cx.text_system());
        gpui_component::Theme::global_mut(cx).mono_font_family = name.into();
        self.reveal_active_tab(cx);
        self.rebuild();
        self.save();
        cx.notify();
    }
    pub fn toggle_animation(&mut self, kind: crate::store::Animation, cx: &mut Context<Self>) {
        use crate::store::Animation;
        let enabled = self.state.animations.preference(kind);
        *enabled = !*enabled;
        self.animation_switches[kind as usize].set_at(*enabled, cx.background_executor().now());
        if !*enabled {
            match kind {
                Animation::Workspace => {
                    self.workspace.reset(self.mode());
                    self.layout_slide.finish();
                }
                Animation::Floating => self.find_slide.finish(),
                Animation::Side => {
                    self.sidebar_slide.finish();
                    self.panel_slide.finish();
                    self.filters_slide.finish();
                }
            }
        }
        self.save();
        cx.notify();
    }
    pub(crate) fn finish_sidebar_resize(&mut self) {
        if self.resize_start.take().is_some() {
            self.save();
        }
    }
    pub fn toggle_sidebar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_slide.is_open() && self.sidebar_focus.contains_focused(w, cx) {
            w.focus(&self.focus);
        }
        self.finish_sidebar_resize();
        self.sidebar_slide
            .set_animated(!self.sidebar_slide.is_open(), self.state.animations.side);
        cx.notify();
    }
    pub fn toggle_panel(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        if page == Page::Notes && (self.files.enabled || self.is_loading(LoadTrigger::Repository)) {
            return;
        }
        self.dismiss_diff_menu(w, cx);
        if self.page == page {
            self.close_panel(w, cx)
        } else {
            self.open_panel(page, w, cx)
        }
    }
    pub fn open_panel(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.page, Page::Settings | Page::Notes) {
            self.return_focus = w.focused(cx);
        }
        self.clear_settings_menu(cx);
        self.server_notices.reveal = None;
        if page == Page::Settings {
            self.refresh_editors(cx);
            self.language_servers[&crate::lsp::LanguageAdapter::Swift]
                .update(cx, |s, cx| s.on_settings_open(cx));
            self.check_launcher(w.window_handle(), crate::launcher::Check::Refresh, cx);
        }
        if page == Page::Settings
            && self
                .integration
                .as_ref()
                .is_some_and(|i| i.ui.settings_badge(cx))
        {
            self.settings_scroll.set_offset(Point::default());
        }
        self.page = page;
        self.commit_swatches();
        self.panel_content = page;
        self.panel_slide
            .set_animated(true, self.state.animations.side);
        w.focus(&self.panel_focus);
        cx.notify();
    }
    pub fn close_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.clear_settings_menu(cx);
        self.server_notices.reveal = None;
        self.page = Page::Review;
        self.commit_swatches();
        self.panel_slide
            .set_animated(false, self.state.animations.side);
        w.focus(self.return_focus.take().as_ref().unwrap_or(&self.focus));
        cx.notify();
    }
    pub(crate) fn clear_code_selection(&mut self, cx: &mut Context<Self>) -> bool {
        if self.selected_diff.is_none() && !self.selection.is_some_and(|(start, end)| start != end)
        {
            return false;
        }
        self.selection = None;
        self.selected_diff = None;
        self.selection_drag = None;
        self.selection_point.set(None);
        cx.notify();
        true
    }

    pub fn selected_code(&self) -> Option<String> {
        if let Some(file) = self.selected_diff {
            return if self.files.enabled {
                Some(
                    self.files
                        .text()?
                        .lines
                        .iter()
                        .map(|l| l.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                )
            } else {
                self.review.files.get(file)?;
                Some(self.diff_text(file))
            };
        }
        let range = self.selection?;
        let file = self.code_file(range.0.file)?;
        crate::selection::selected_text(&file.lines, range)
    }
    fn visible_line_ids(&self, file: usize) -> Vec<usize> {
        let f = &self.review.files[file];
        if let Some(d) = self.projection(file) {
            return d
                .unified
                .iter()
                .enumerate()
                .filter(|(i, _)| !d.gaps.iter().any(|g| g.hidden.contains(i)))
                .map(|(_, &(a, b))| b.or(a).unwrap())
                .collect();
        }
        f.lines
            .iter()
            .enumerate()
            .filter(|(i, l)| l.kind != Kind::Hunk && !f.gaps.iter().any(|g| g.hidden.contains(i)))
            .map(|(i, _)| i)
            .collect()
    }
    pub fn diff_text(&self, file: usize) -> String {
        self.visible_line_ids(file)
            .iter()
            .map(|&i| self.review.files[file].lines[i].text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub(crate) fn file_selection_range(&self, file: usize) -> Option<(Pos, Pos)> {
        let ids = self.visible_line_ids(file);
        let lines = &self.review.files[file].lines;
        let first = *ids.first()?;
        let last = *ids.last()?;
        let side = [Side::Source, Side::Base]
            .into_iter()
            .find(|s| ids.iter().all(|&i| s.number(&lines[i]).is_some()))?;
        Some((
            Pos {
                file,
                side,
                line: first,
                byte: 0,
            },
            Pos {
                file,
                side,
                line: last,
                byte: lines[last].text.len(),
            },
        ))
    }
    pub fn focused_field(&self, w: &Window, cx: &App) -> Option<&Entity<InputState>> {
        [
            &self.ui.quick,
            &self.ui.find,
            &self.ui.note,
            &self.ui.include,
            &self.ui.exclude,
            &self.ui.branches,
            &self.ui.commits,
        ]
        .into_iter()
        .find(|field| field.read(cx).focus_handle(cx).is_focused(w))
    }
    pub fn open_checkout(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.review.root.as_os_str().is_empty()
            && (self.state.repo == path
                || (self
                    .state
                    .repo
                    .canonicalize()
                    .ok()
                    .is_some_and(|current| Some(current) == path.canonicalize().ok())))
        {
            return;
        }
        if self.draft.is_some() || self.group_dialog.is_some() {
            self.warn(
                "Save or cancel the current note or group edit before changing checkouts.",
                cx,
            );
            return;
        }
        self.panel_slide
            .set_animated(false, self.state.animations.side);
        self.page = Page::Review;
        self.resume_repository(path, ToastOrigin::UserAction, cx);
    }
    pub fn pick_repo(&mut self, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose repository".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = pick.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(p) = paths.first() {
                        this.open_checkout(p.clone(), cx)
                    }
                }
                Ok(Err(e)) => {
                    this.action_error(e.to_string(), cx);
                    cx.notify()
                }
                _ => {}
            });
        })
        .detach()
    }
    pub(crate) fn can_edit_notes(&self) -> bool {
        self.can_navigate_notes()
    }
    pub(crate) fn can_navigate_notes(&self) -> bool {
        !self.files.enabled
            && !self.is_loading(LoadTrigger::Refresh)
            && !self.is_loading(LoadTrigger::Repository)
            && self.incoming.is_none()
            && self.review_load.is_none()
    }

    pub(crate) fn begin_file_note(&mut self, file: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_edit_notes() {
            return;
        }
        if self.draft.is_some() {
            self.warn("Save or cancel the current note before adding another.", cx);
            return;
        }
        self.collapsed.remove(&file);
        let note = Note::for_file(&self.review, file);
        self.start_draft(None, note, Some(Anchor::File(file)), w, cx);
    }
    pub fn begin_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(range) = self.selection {
            self.begin_range_note(range, w, cx);
        }
    }
    pub(crate) fn begin_range_note(
        &mut self,
        (a, b): (Pos, Pos),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_edit_notes()
            && let Some(note) = Note::from_range(&self.review, a, b)
        {
            let anchor = Anchor::Lines(a.file, a.line.min(b.line), a.line.max(b.line));
            self.start_draft(None, note, Some(anchor), w, cx);
        }
    }
    pub fn edit_note(
        &mut self,
        index: usize,
        inline: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_notes() {
            return;
        }
        let Some((note, &location)) = self.state.notes.get(index).zip(self.anchors.get(index))
        else {
            return;
        };
        let anchor = if inline { location } else { None };
        self.start_draft(Some(index), note.clone(), anchor, w, cx);
    }
    fn start_draft(
        &mut self,
        index: Option<usize>,
        note: Note,
        anchor: Option<Anchor>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.inline_draft.is_some() && self.visible_inline_draft().is_none() {
            self.warn(
                "Save or cancel the unfinished note in the other group first.",
                cx,
            );
            return;
        }
        if anchor.is_none() {
            self.open_panel(Page::Notes, w, cx);
        } else if self.page != Page::Review && !self.dock_panel(w) {
            self.close_panel(w, cx);
        }
        self.ui.note_scroll.set_offset(Point::default());
        self.set_field(self.ui.note.clone(), note.comment.clone(), w, cx);
        let update_diff = self.inline_draft.is_some() || anchor.is_some();
        self.inline_draft = anchor;
        self.note_revision += 1;
        self.reveal_panel_edit = anchor.is_none().then_some(self.note_revision);
        self.draft = Some((index, note));
        if self.inline_draft.is_some() {
            self.fit_workspace_inputs(w, cx);
        }
        self.selected_diff = None;
        self.selection = None;
        self.selection_drag = None;
        if update_diff {
            self.rebuild_notes(cx);
        }
        if let Some(ix) = self.draft_row {
            self.scroll.scroll_to_reveal_item(ix);
            self.pending_reveal = Some(DiffReveal::Visible(ix));
        }
        self.ui.note.update(cx, |s, cx| s.focus(w, cx));
        cx.notify();
    }
    fn focus_after_note_edit(&self, w: &mut Window) {
        w.focus(if self.inline_draft.is_none() && self.page == Page::Notes {
            &self.panel_focus
        } else {
            &self.focus
        });
    }
    fn discard_note_draft(&mut self) {
        self.note_revision += 1;
        self.draft = None;
        self.inline_draft = None;
    }
    pub fn cancel_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.focus_after_note_edit(w);
        let inline = self.inline_draft.is_some();
        self.discard_note_draft();
        if inline {
            self.rebuild_notes(cx);
        }
        cx.notify();
    }
    pub fn resolve_note(&mut self, i: usize, cx: &mut Context<Self>) {
        let was_resolved = self.state.notes[i].resolved;
        self.state.notes[i].resolved = !was_resolved;
        if let Some(origin) = &mut self.state.notes[i].origin {
            origin.local_resolution = true;
        }
        if self.page == Page::Notes {
            self.note_transfers
                .entry(i)
                .or_insert_with(|| Slide::note_transfer(was_resolved))
                .set_at(!was_resolved, cx.background_executor().now());
        }
        if self
            .draft
            .as_ref()
            .is_some_and(|(edited, _)| *edited == Some(i))
        {
            self.draft = None;
            self.inline_draft = None;
        }
        self.notes_changed(cx);
    }
    fn notes_changed(&mut self, cx: &mut Context<Self>) {
        self.save_review(crate::store::Change::Notes);
        self.update_notes(cx);
    }
    fn update_notes(&mut self, cx: &mut Context<Self>) {
        self.anchors();
        self.rebuild_notes(cx);
        cx.notify();
    }
    pub fn save_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_edit_notes() || self.draft.is_none() {
            return;
        }
        let comment = self.ui.note.read(cx).value().trim().to_owned();
        if comment.is_empty() {
            self.warn("Enter a review note first.", cx);
            return;
        }
        if let Some((index, mut n)) = self.draft.take() {
            n.comment = comment;
            if let Some(i) = index {
                self.state.notes[i] = n
            } else {
                self.state.notes.push(n)
            }
            self.focus_after_note_edit(w);
            self.inline_draft = None;
            self.notes_changed(cx);
            self.selected_diff = None;
            self.selection = None;
            self.selection_drag = None;
        }
        cx.notify()
    }
    pub fn copy_notes(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let r = &self.review;
        let notes: Vec<_> = self
            .state
            .notes
            .iter()
            .enumerate()
            .filter(|(i, n)| {
                n.belongs(r, self.session.as_ref()) && index.map_or(!n.resolved, |ix| ix == *i)
            })
            .map(|(i, n)| n.format(r, self.anchors[i]))
            .collect();
        if notes.is_empty() {
            self.warn("No open notes to copy.", cx);
            return;
        }
        let text = format!(
            "Code review for branch {} @ {}\n\n{}",
            r.source,
            r.revision_label(&r.head),
            notes.join("\n\n")
        );
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copy_sequence += 1;
        let token = self.copy_sequence;
        self.copied.insert(index, token);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |v, cx| {
                v.copied.retain(|_, current| *current != token);
                cx.notify();
            });
        })
        .detach();
        cx.notify()
    }
    pub fn open_file(&mut self, fi: usize, cx: &mut Context<Self>) {
        let Some(f) = self.review.files.get(fi) else {
            return;
        };
        let selected = self.selection.map(|(p, _)| p).filter(|p| p.file == fi);
        let line = selected
            .and_then(|p| f.source_line_at(p.line, self.projection(fi)))
            .unwrap_or(1);
        if let Some(target) = crate::editor::EditorTarget::from_review(&self.review, f, line) {
            self.open_target(target, cx);
        }
    }
    pub fn open_note_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(target) = crate::editor::EditorTarget::from_note(
            &self.review,
            &self.state.notes[index],
            self.anchors[index],
        ) {
            self.open_target(target, cx);
        }
    }
    pub(crate) fn open_target(
        &mut self,
        target: crate::editor::EditorTarget,
        cx: &mut Context<Self>,
    ) {
        if self.editors.is_empty() {
            return;
        }
        self.editor_request += 1;
        self.editor_warning = None;
        let id = self.editor_request;
        let line = target.line;
        let pending = cx.background_spawn(async move { target.destination() });
        cx.spawn(async move |this, cx| {
            let result = pending.await;
            let _ = this.update(cx, |v, cx| {
                if id != v.editor_request || v.editors.is_empty() {
                    return;
                }
                match result {
                    Ok(crate::editor::Destination::Open(path)) => v.open_path(path, line, cx),
                    Ok(crate::editor::Destination::ConfirmLocal(path)) => {
                        v.editor_warning = Some((path, line))
                    }
                    Err(e) => v.action_error(format!("{e:#}"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn confirm_local_copy(&mut self, request: usize, cx: &mut Context<Self>) {
        if self.editor_request == request
            && let Some((path, line)) = self.editor_warning.take()
        {
            self.open_path(path, line, cx);
        }
    }

    pub(crate) fn active_editor(&self) -> Option<&crate::editor::Editor> {
        crate::editor::preferred(&self.editors, &self.state.editor)
    }

    fn refresh_editors(&mut self, cx: &mut Context<Self>) {
        self.scan_editors(None, cx);
    }

    fn open_path(&mut self, path: PathBuf, line: usize, cx: &mut Context<Self>) {
        self.scan_editors(Some((path, line)), cx);
    }

    fn scan_editors(&mut self, target: Option<(PathBuf, usize)>, cx: &mut Context<Self>) {
        self.editor_scan += 1;
        let scan = self.editor_scan;
        let request = self.editor_request;
        let saved = self.state.editor.clone();
        let window = self.window;
        let discover = self.discover_editors;
        let work = cx.background_spawn(async move {
            let editors = discover();
            let opened = target.map(|(path, line)| {
                let editor = crate::editor::preferred(&editors, &saved)
                    .ok_or_else(|| anyhow::anyhow!("No supported editors found"))?;
                editor.open(&path, line)?;
                Ok::<_, anyhow::Error>((editor.name, path))
            });
            (editors, opened)
        });
        cx.spawn(async move |this, cx| {
            let (editors, opened) = work.await;
            let _ = window.update(cx, |_, w, cx| {
                let _ = this.update(cx, |v, cx| {
                    if scan == v.editor_scan && v.editors != editors {
                        v.editors = editors;
                        v.dismiss_diff_menu(w, cx);
                        v.dismiss_editor_choices(w, cx);
                        if v.editors.is_empty() {
                            v.editor_warning = None;
                        }
                        cx.notify();
                    }
                    if request == v.editor_request
                        && let Some(result) = opened
                    {
                        match result {
                            Ok((label, path)) => {
                                v.path_success(format!("Opened in {label}"), path, cx)
                            }
                            Err(e) => v.action_error(format!("{e:#}"), cx),
                        }
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }
}
