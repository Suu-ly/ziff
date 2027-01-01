use super::*;
use crate::integration::*;
use crate::navigation::{PickerKind, RefSide};
use gpui::{App, Div, Stateful, div, point, prelude::*, px, size};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;

struct Fixture {
    legacy_owner: bool,
    repo: PathBuf,
}

fn target(number: u64) -> Target {
    Target {
        repo: "group/repo".into(),
        number,
    }
}

impl ReviewProvider for Fixture {
    fn edition_version(&self) -> &'static str {
        "9.8.7"
    }

    fn agent_actions(&self) -> &'static [AgentAction] {
        const ACTIONS: &[AgentAction] = &[AgentAction::open_review("mr open", "Open a fixture")];
        ACTIONS
    }
    fn id(&self) -> &'static str {
        if self.legacy_owner {
            "fixture"
        } else {
            "alternate"
        }
    }
    fn owns_legacy_reviews(&self) -> bool {
        self.legacy_owner
    }
    fn validate(&self, input: &str) -> Result<(), &'static str> {
        if input.starts_with("review:") {
            Ok(())
        } else {
            Err("Invalid review")
        }
    }
    fn authenticate(&self, _: &Operation) -> anyhow::Result<SessionChange> {
        if self.repo.join("expired-session").exists() {
            anyhow::bail!("Sign in to continue");
        }
        Ok(SessionChange::Existing)
    }
    fn resolve(&self, request: Request<'_, str>) -> anyhow::Result<Vec<ReviewChoice>> {
        let choice = |number: u64| ReviewChoice {
            target: target(number),
            label: number.to_string(),
        };
        match request.value.split('?').next().unwrap() {
            "review:list" => Ok(vec![choice(19), choice(20)]),
            "review:missing" => anyhow::bail!("Missing change"),
            "review:slow" => {
                request.operation.output(Command::new("sleep").arg("5"))?;
                unreachable!()
            }
            "review:19" => Ok(vec![choice(19)]),
            "review:21" => Ok(vec![choice(21)]),
            _ => Ok(vec![choice(20)]),
        }
    }
    fn matches_remote(&self, _: &Target, url: &str) -> bool {
        url == "git@example.invalid:group/repo.git" || Path::new(url) == self.repo
    }
    fn load(&self, request: Request<'_, Target>) -> anyhow::Result<Snapshot> {
        anyhow::ensure!(
            matches!(request.value.number, 20 | 21),
            "Unavailable review"
        );
        let rev = |branch| -> anyhow::Result<String> {
            Ok(
                String::from_utf8(git::git(&self.repo, &["rev-parse", branch])?)?
                    .trim()
                    .to_owned(),
            )
        };
        let mut snapshot = if self.repo.join("new-comment").exists() {
            snapshot(&[("new", "Inserted comment"), ("c", "Example note")])
        } else {
            snapshot(&[("c", "Example note")])
        };
        snapshot.version = Revision {
            source: rev("topic")?,
            base: rev("main")?,
            target: rev("topic")?,
            source_ref: None,
        };
        snapshot.source = "remote-topic".into();
        if request.value.number == 21 {
            snapshot.version.base = rev("review-base")?;
            snapshot.version.target = snapshot.version.base.clone();
        }
        if self.repo.join("unavailable").exists() {
            snapshot.discussions = None;
        } else {
            let thread = &mut snapshot.discussions.as_mut().unwrap()[0];
            thread.resolved = self.repo.join("resolved").exists();
            let path = if self.repo.join("moved-comment").exists() {
                "moved.txt"
            } else {
                "file00.txt"
            };
            thread.positions[0].path = Some(path.into());
        }
        Ok(snapshot)
    }
    fn label(&self, target: &Target) -> String {
        format!("Review {}", target.number)
    }
}

#[derive(Default)]
struct TestUi {
    settings_badge: bool,
}
impl IntegrationUi for TestUi {
    fn command(&self) -> ReviewCommand {
        ReviewCommand {
            label: "Open Review",
            shortcut: "cmd-n",
        }
    }
    fn attach(&mut self, _: ReviewHost, _: &mut App) {}
    fn signed_in(&self, _: &mut App) {}
    fn settings_badge(&self, _: &App) -> bool {
        self.settings_badge
    }
    fn settings(&self, _: Palette, _: &App) -> (&'static str, Div) {
        (
            "Fixture",
            div()
                .debug_selector(|| "Fixture settings".into())
                .h(dp(28.)),
        )
    }
    fn modal_style(&self) -> ModalStyle {
        ModalStyle {
            width: 600.,
            field_height: 48.,
            trailing_width: 40.,
            hint: "Review link",
        }
    }
    fn modal(&self, m: ReviewModal) -> Stateful<Div> {
        let button = div()
            .id("submit")
            .debug_selector(|| "Submit".into())
            .absolute()
            .right(dp(4.))
            .top(dp(4.))
            .size(dp(40.))
            .when(m.can_submit, |b| {
                b.on_click(move |_, _, cx| m.host.submit(None, cx))
            });
        m.surface
            .child(
                div()
                    .relative()
                    .debug_selector(|| "Picker search".into())
                    .h(dp(48.))
                    .flex_shrink_0()
                    .child(m.input.disabled(m.busy))
                    .children(m.placeholder)
                    .child(button)
                    .child(m.separator),
            )
            .children(m.results)
    }
}

pub(super) fn fixture(path: &Path) -> Option<Integration> {
    Some(Integration {
        provider: Arc::new(Fixture {
            legacy_owner: false,
            repo: path.into(),
        }),
        ui: Box::new(TestUi::default()),
    })
}

fn snapshot(posts: &[(&str, &str)]) -> Snapshot {
    Snapshot {
        source: "topic".into(),
        destination: "main".into(),
        same_repository: true,
        version: Revision {
            source: "a".repeat(40),
            base: "c".repeat(40),
            target: "b".repeat(40),
            source_ref: None,
        },
        discussions: Some(vec![Discussion {
            id: "thread".into(),
            resolved: false,
            outdated: false,
            positions: vec![Position {
                path: Some("after.rs".into()),
                side: Some(Side::Source),
                start_line: Some(1),
                start_column: Some(2),
                end_column: Some(4),
                ..Default::default()
            }],
            comments: posts
                .iter()
                .map(|&(id, content)| Comment {
                    id: id.into(),
                    author: "reviewer".into(),
                    content: content.into(),
                })
                .collect(),
        }]),
    }
}

#[gpui::test]
fn header_badges_follow_zoom_and_settings_visibility(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_with(&repo, fixture(repo.path()), cx);
    assert!(cx.debug_bounds("Settings badge").is_none());
    assert!(cx.debug_bounds("Open notes badge").is_none());
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.integration.as_mut().unwrap().ui = Box::new(TestUi {
                settings_badge: true,
            });
            cx.notify();
        })
    });
    notes::show_notes(&view, cx, &["Check this line"]);
    for (keys, factor) in [
        ("", 1.),
        ("cmd-- cmd--", 0.75),
        ("cmd-0 cmd-= cmd-= cmd-= cmd-= cmd-= cmd-=", 2.),
    ] {
        if !keys.is_empty() {
            cx.simulate_keystrokes(keys);
        }
        let count = cx.debug_bounds("Open notes badge").unwrap();
        let dot = cx.debug_bounds("Settings badge").unwrap();
        let settings = cx.debug_bounds("Settings").unwrap();
        let diameter = px(16. * factor);
        assert_eq!(count.size, size(diameter, diameter));
        assert!(count.right() <= settings.left());
        assert!((dot.size.width - px(6. * factor)).abs() <= px(0.5));
        assert!((dot.size.height - px(6. * factor)).abs() <= px(0.5));
        assert!(dot.left() > settings.center().x && dot.right() < settings.right());
        assert!(dot.top() > settings.top() && dot.bottom() < settings.center().y);
    }
    let dot = cx.debug_bounds("Settings badge").unwrap();
    cx.simulate_click(dot.center(), Default::default());
    assert!(cx.update(|_, cx| view.read(cx).page == crate::viewer::Page::Settings));
}

#[gpui::test]
fn access_depends_on_the_registered_integration(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_, view, cx) = open_with(&repo, fixture(repo.path()), cx);
    cx.simulate_keystrokes("cmd-,");
    finish_transition(cx, crate::motion::PANEL_DURATION);
    assert!(cx.debug_bounds("Fixture settings").is_some());
    cx.simulate_keystrokes("escape cmd-n");
    cx.simulate_input("bad");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(
            v.picker.as_ref().unwrap().review_error.as_deref(),
            Some("Invalid review")
        );
        assert!(!v.review_busy());
        assert_eq!(v.state.shortcuts.commands().count(), 13);
    });
}

#[gpui::test]
fn standard_has_no_integration_command(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_, view, cx) = open_view(&repo, cx);
    cx.simulate_keystrokes("cmd-n");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.picker.is_none());
        assert_eq!(v.state.shortcuts.commands().count(), 12);
    });
}

fn scroll_body(cx: &mut gpui::VisualTestContext, scroll: &gpui::ScrollHandle, delta: gpui::Pixels) {
    cx.simulate_event(gpui::ScrollWheelEvent {
        position: scroll.bounds().center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), delta)),
        ..Default::default()
    });
    cx.run_until_parked();
}

#[gpui::test]
fn long_review_choices_reserve_space_for_the_repository(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_with(&repo, fixture(repo.path()), cx);
    cx.simulate_resize(size(px(410.), px(370.)));
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("review:list");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let choices = &mut v.picker.as_mut().unwrap().requests;
            choices[1].label = format!("#20  {}", "feature".repeat(40));
            cx.notify();
        })
    });
    advance_animation(cx, 200);
    let row = cx.debug_bounds("review-choice-1").unwrap();
    let repo = cx.debug_bounds("Repository group/repo").unwrap();
    assert!(repo.size.width > px(0.) && repo.right() <= row.right());
    assert!(repo.left() > row.center().x);
    cx.simulate_mouse_move(row.center(), None, Default::default());
    cx.run_until_parked();
    advance_animation(cx, 600);
    assert!(cx.debug_bounds("Full review label").is_some());
}

#[gpui::test]
fn long_review_errors_scroll_to_both_edges_beneath_the_input(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_, view, cx) = open_with(&repo, fixture(repo.path()), cx);
    cx.simulate_resize(size(px(410.), px(370.)));
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("review:20");
    advance_animation(cx, 150);
    let (scroll, edge) = cx.update(|_, cx| {
        let picker = view.read(cx).picker.as_ref().unwrap();
        (picker.scroll.clone(), picker.edge.clone())
    });
    for (theme, step) in [("GitHub Light", 0), ("GitHub Dark", 1), ("GitHub Dark", 1)] {
        let zoom = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.theme = theme.into();
                v.set_theme(w, cx);
                v.change_zoom(step, w, cx);
                v.picker
                    .as_mut()
                    .unwrap()
                    .show_review_error("Cannot load this merge request. ".repeat(32));
                cx.notify();
                v.state.zoom
            })
        });
        advance_animation(cx, 16);
        let field = cx.debug_bounds("Picker search").unwrap();
        let body = scroll.bounds();
        let error = cx.debug_bounds("Error text").unwrap();
        let icon = cx.debug_bounds("Error icon").unwrap();
        assert_eq!(field.bottom(), body.top());
        assert!(body.bottom() <= px(370.) - zoom.px(12.) + px(1.));
        assert!((error.top() - body.top()).abs() <= px(1.));
        assert!((icon.left() - body.left() - zoom.px(16.)).abs() <= px(1.));
        assert!((error.left() - icon.right() - zoom.px(8.)).abs() <= px(1.));
        assert!(scroll.max_offset().height > px(0.) && !edge.scrolled());
        scroll_body(cx, &scroll, -scroll.max_offset().height);
        assert!(edge.scrolled());
        assert_eq!(cx.debug_bounds("Picker search").unwrap(), field);
        let last = cx.debug_bounds("Error text").unwrap();
        assert!((body.bottom() - last.bottom() - zoom.px(8.)).abs() <= px(1.));
    }
    // Editing the URL removes the long error and returns the viewport to the top.
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("invalid");
    advance_animation(cx, 16);
    assert!(!edge.scrolled());
    assert_eq!(scroll.offset().y, px(0.));
    assert_eq!(scroll.max_offset().height, px(0.));
    assert!(cx.update(|_, cx| view.read(cx).review_link(None, cx).is_none()));
}

#[gpui::test]
fn loading_protects_the_link_and_panel(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_, view, cx) = open_with(&repo, fixture(repo.path()), cx);
    let link = "review:20";
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input(link);
    advance_animation(cx, 150);
    let button = cx.debug_bounds("Submit").unwrap();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.review_load = Some(std::sync::Arc::new(()));
            cx.notify();
        })
    });
    for theme in ["GitHub Light", "GitHub Dark"] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.state.theme = theme.into();
                v.set_theme(w, cx);
                assert!(v.review_busy() && v.review_link(None, cx).is_none());
            })
        });
        advance_animation(cx, 16);
        assert_eq!(cx.debug_bounds("Submit"), Some(button));
    }
    cx.simulate_keystrokes("escape cmd-p cmd-d cmd-, cmd-n enter");
    cx.simulate_click(gpui::point(px(5.), px(600.)), Default::default());
    cx.simulate_click(button.center(), Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.review_busy() && !v.files.enabled && v.page == crate::viewer::Page::Review);
            assert_eq!(v.ui.quick.read(cx).value().as_str(), link);
            v.review_load = None;
            cx.notify();
        })
    });
    advance_animation(cx, 16);
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| view.read(cx).picker.is_none()));
}

#[gpui::test]
fn cancelling_inline_progress_keeps_the_link_and_previous_comparison(
    cx: &mut gpui::TestAppContext,
) {
    let (upstream, checkout) = remote_review_checkout();
    let (_data, view, cx) = open_with(&checkout, fixture(upstream.path()), cx);
    let (release, gate) = async_channel::bounded(1);
    cx.simulate_keystrokes("cmd-n");
    advance_animation(cx, 250);
    let input = cx.debug_bounds("Picker placeholder").unwrap();
    cx.simulate_input("review:21");
    let head = cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.comparison_gate = Some(gate);
            v.submit_review(None, cx);
            v.review.head.clone()
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("escape");
    advance_animation(cx, 250);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.review_busy());
        assert_eq!(v.load_progress().unwrap().0, "Indexing changes…");
        assert!(v.toasts.ids().is_empty());
    });
    let message = cx.debug_bounds("Picker message").unwrap();
    assert_eq!(message.left(), input.left());
    let cancel = cx.debug_bounds("Cancel review").unwrap();
    cx.simulate_click(cancel.center(), Default::default());
    cx.run_until_parked();
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.load_progress().is_none() && v.session.is_none());
        assert_eq!(v.review.head, head);
        assert!(v.picker.as_ref().unwrap().review_error.is_none());
        assert_eq!(v.ui.quick.read(cx).value().as_str(), "review:21");
        assert!(v.review_link(None, cx).is_some());
    });
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).session.is_some()));
}

#[gpui::test]
fn timeout_unlocks_the_panel_for_retry(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_with(&repo, fixture(repo.path()), cx);
    let link = "review:slow";
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input(link);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.submit_review_with_budget(None, std::time::Duration::from_millis(70), cx);
            v.submit_review(None, cx);
            v.dismiss_picker(w, cx);
            assert!(v.review_busy());
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.review_busy());
        assert!(v.review_link(None, cx).is_some());
        assert_eq!(v.ui.quick.read(cx).value().as_str(), link);
        assert!(
            v.picker
                .as_ref()
                .unwrap()
                .review_error
                .as_deref()
                .unwrap()
                .contains("timed out after 15 seconds")
        );
    });
    cx.simulate_keystrokes("escape");
    assert!(cx.update(|_, cx| view.read(cx).picker.is_none()));
}

#[test]
fn provider_help_uses_qualified_names_and_describes_intermediate_replies() {
    let fixture = Fixture {
        legacy_owner: true,
        repo: PathBuf::new(),
    };
    let registry = crate::agent::Registry::new(Some(&fixture));
    let version = registry
        .discovery(&["--version".into()], true)
        .unwrap()
        .unwrap();
    assert_eq!(version["cli_version"], fixture.edition_version());
    let tokens = ["fixture", "mr", "open", "--help"].map(str::to_owned);
    let catalog = registry.discovery(&tokens, true).unwrap().unwrap();
    assert_eq!(catalog["cli_version"], version["cli_version"]);
    let action = &catalog["actions"][0];
    assert_eq!(action["name"], "fixture mr open");
    assert!(
        action["example"]
            .as_str()
            .unwrap()
            .contains("ziff fixture mr open")
    );
    let variants = action["result_schema"]["oneOf"].as_array().unwrap();
    let statuses: Vec<_> = variants
        .iter()
        .map(|v| v["properties"]["status"]["const"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["ready", "choose", "checkout_required"]);
}

#[gpui::test]
fn agent_disambiguates_external_reviews_and_keeps_notes_local(cx: &mut gpui::TestAppContext) {
    use crate::agent::Intent;
    let (upstream, checkout) = remote_review_checkout();
    let extension = fixture(upstream.path());
    let (data, view, cx) = open_with(&checkout, extension, cx);
    let open = |selection: Option<&str>| Intent::OpenReview {
        link: "review:list".into(),
        selection: selection.map(String::from),
    };
    let send = |cx: &mut gpui::VisualTestContext, intent| {
        automation::request(cx, &view, checkout.path(), intent)
    };
    let initial = send(cx, Intent::Status);
    let options = send(cx, open(None));
    assert_eq!(options["status"], "choose", "{options}");
    let id = options["choices"][1]["id"].as_str().unwrap();
    assert_eq!(id, "group/repo!20");
    let other = panels::comparison(1);
    let missing = automation::request(cx, &view, other.path(), open(Some(id)));
    assert_eq!(missing["status"], "checkout_required");
    assert_eq!(
        send(cx, open(Some("other!20")))["error"]["code"],
        "load_failed"
    );
    assert_eq!(initial, send(cx, Intent::Status));
    let ready = send(cx, open(Some(id)));
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(ready["merge_request"]["number"], 20);
    let result = send(
        cx,
        Intent::AddNote {
            review: ready["review"].as_str().unwrap().into(),
            position: Position {
                path: Some("file00.txt".into()),
                side: Some(Side::Source),
                start_line: Some(1),
                end_line: Some(2),
                ..Default::default()
            },
            message: "Local feedback".into(),
        },
    );
    assert_eq!(result["status"], "saved", "{result}");
    let saved = State::load(data.path()).unwrap();
    assert!(saved.notes.iter().any(|n| n.origin.is_some()));
    assert!(
        saved
            .notes
            .iter()
            .any(|n| n.origin.is_none() && n.comment == "Local feedback")
    );
}

pub(super) fn remote_review_checkout() -> (tempfile::TempDir, tempfile::TempDir) {
    let upstream = panels::comparison(1);
    let origin = upstream.path();
    run(origin, &["branch", "remote-topic", "topic"]);
    run(origin, &["branch", "review-base", "main"]);
    run(origin, &["switch", "-q", "main"]);
    let checkout = tempfile::tempdir().unwrap();
    let local = checkout.path();
    run(
        local,
        &[
            "clone",
            "-q",
            "--no-local",
            "--single-branch",
            origin.to_str().unwrap(),
            ".",
        ],
    );
    run(local, &["config", "user.name", "Local author"]);
    run(local, &["config", "user.email", "local@example.invalid"]);
    run(
        local,
        &[
            "commit",
            "--no-gpg-sign",
            "--allow-empty",
            "-qm",
            "local only",
        ],
    );
    run(local, &["branch", "remote-topic"]);
    // Both names match the provider. Alphabetical ordering must not beat origin.
    run(
        local,
        &["remote", "add", "alternate", origin.to_str().unwrap()],
    );
    (upstream, checkout)
}

fn open_remote_review(cx: &mut gpui::VisualTestContext) {
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("review:21");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
}

#[gpui::test]
fn only_manual_refresh_flashes_a_repeated_review_warning(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = remote_review_checkout();
    let (_data, view, cx) = open_with(&checkout, fixture(upstream.path()), cx);
    fs::write(upstream.path().join("unavailable"), "").unwrap();
    open_remote_review(cx);
    advance_animation(cx, 300);
    let original = cx.update(|_, cx| view.read(cx).toasts.ids());
    assert_eq!(original.len(), 1);
    cx.update(|_, cx| view.update(cx, |v, cx| v.background_refresh(cx)));
    cx.run_until_parked();
    advance_animation(cx, 54);
    assert!(toast_flashes(&view, cx).is_empty());
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    advance_animation(cx, 54);
    assert_eq!(toast_flashes(&view, cx), [(original[0], 1.)]);
    assert_eq!(cx.update(|_, cx| view.read(cx).toasts.ids()), original);
}

#[gpui::test]
fn leaving_review_for_same_branches_previews_the_branch_groups(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = remote_review_checkout();
    let data = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(checkout.path()).unwrap();
    let source = "origin/remote-topic";
    let target = "origin/main";
    let legacy = serde_json::json!({
        "repo": root,
        "groups": [[{"Branches": {"root":root, "source":source, "target":target}},
            {"last_id":1, "named":[{"id":1,"name":"Payments"}], "assignments":{"file00.txt":1}}]]
    });
    fs::write(data.path().join("review.json"), legacy.to_string()).unwrap();
    let (view, cx) = open_profile(data.path(), fixture(upstream.path()), cx);
    open_remote_review(cx);
    let (release, gate) = async_channel::bounded(1);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(v.session.is_some());
            assert_eq!(
                (v.review.source.as_str(), v.review.target.as_str()),
                (source, target)
            );
            assert_eq!(v.groups.owner(0), crate::groups::UNASSIGNED);
            v.comparison_gate = Some(gate);
            v.pick_revision(PickerKind::Branch(RefSide::Target), w, cx);
            let index = v.review.refs.iter().position(|r| r.name == target).unwrap();
            v.choose_result(index, w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.tree_ready());
        assert_eq!(v.header_counts().unwrap().group.unwrap().files, 1);
        assert_eq!(v.tree_files(), [0]);
    });
    release.try_send(()).unwrap();
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.session.is_none());
        assert_eq!(v.groups.active(), 1);
        assert_eq!(v.groups.owner(0), 1);
        assert_eq!(v.shown, [0]);
    });
}

#[gpui::test]
fn unchanged_comment_refresh_allows_another_session_to_save(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = remote_review_checkout();
    let (data, view, cx) = open_with(&checkout, fixture(upstream.path()), cx);
    open_remote_review(cx);
    let mut other = Profile::open(data.path(), None, None);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            assert!(v.session.is_some());
            other
                .storage
                .activate(&mut other.state, &v.review, v.session.as_ref())
                .unwrap();
            assert_eq!(other.state.notes.len(), 1);
            v.refresh(cx);
        })
    });
    cx.run_until_parked();
    other.state.notes[0].resolved = true;
    other
        .storage
        .write(&mut other.state, Change::Notes)
        .unwrap();
    assert!(State::load(data.path()).unwrap().notes[0].resolved);

    // A real import in the now-stale window must still respect the other edit.
    fs::write(upstream.path().join("new-comment"), "").unwrap();
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| assert_eq!(view.read(cx).state.notes.len(), 2));
    let saved = State::load(data.path()).unwrap();
    assert_eq!(saved.notes.len(), 1);
    assert!(saved.notes[0].resolved);
}

#[gpui::test]
fn external_refresh_rebinds_a_panel_edit_when_imports_shift(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = remote_review_checkout();
    let (data, view, cx) = open_with(&checkout, fixture(upstream.path()), cx);
    open_remote_review(cx);
    let original = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.edit_note(0, false, w, cx);
            v.state.notes[0].origin.as_ref().unwrap().id.clone()
        })
    });
    cx.run_until_parked();
    cx.simulate_keystrokes("cmd-a");
    cx.simulate_input("work in progress");
    // The commits stay the same, but the first imported slot changes identity.
    fs::write(upstream.path().join("new-comment"), "").unwrap();
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.can_edit_notes() && v.inline_draft.is_none());
        assert_eq!(v.draft.as_ref().unwrap().0, Some(1));
        assert_eq!(v.ui.note.read(cx).value().as_str(), "work in progress");
        assert_eq!(v.state.notes[1].comment, "Example note");
    });
    let save = cx.debug_bounds("Save note").unwrap().center();
    cx.simulate_click(save, Default::default());
    let saved = State::load(data.path()).unwrap();
    assert_eq!(saved.notes[0].comment, "Inserted comment");
    assert_eq!(saved.notes[1].comment, "work in progress");
    assert!(saved.notes[1].origin.as_ref().unwrap().id == original);
}

#[gpui::test]
fn external_refresh_follows_a_renamed_and_reordered_comment(cx: &mut gpui::TestAppContext) {
    for (inline, expanded) in [(false, true), (false, false), (true, false)] {
        let (upstream, checkout) = remote_review_checkout();
        let root = upstream.path();
        run(root, &["switch", "-q", "topic"]);
        fs::write(root.join("file00.txt"), "first\nsecond\n").unwrap();
        commit(root, "unique selection");
        run(root, &["branch", "-f", "remote-topic", "topic"]);
        let (data, view, cx) = open_with(&checkout, fixture(root), cx);
        open_remote_review(cx);
        let original = cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.resolved_slide.set_animated(expanded, false);
                v.edit_note(0, inline, w, cx);
                v.state.notes[0].origin.as_ref().unwrap().id.clone()
            })
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("unsaved");
        run(root, &["mv", "file00.txt", "moved.txt"]);
        commit(root, "rename the reviewed file");
        run(root, &["branch", "-f", "remote-topic", "topic"]);
        for flag in ["moved-comment", "new-comment", "resolved"] {
            fs::write(root.join(flag), "").unwrap();
        }
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                let current = &v.state.notes[1];
                assert_eq!(current.origin.as_ref().unwrap().id, original);
                assert_eq!(current.path, Path::new("moved.txt"));
                assert!(current.resolved && v.anchors[1].is_some());
                assert_eq!(current.comment, "Example note");
                assert_eq!(v.resolved_slide.is_open(), expanded);
                if inline || expanded {
                    let (index, draft) = v.draft.as_ref().unwrap();
                    assert_eq!(*index, Some(1));
                    assert_eq!(draft.path, current.path);
                    assert_eq!(v.inline_draft, if inline { v.anchors[1] } else { None });
                    assert_eq!(v.draft_row.is_some(), inline);
                    assert_eq!(v.ui.note.read(cx).value().as_str(), "unsaved");
                    v.save_note(w, cx);
                } else {
                    assert!(v.draft.is_none());
                    v.resolved_slide.set_animated(true, false);
                    v.edit_note(1, false, w, cx);
                    assert_eq!(v.ui.note.read(cx).value().as_str(), "Example note");
                }
            })
        });
        let saved = State::load(data.path()).unwrap();
        assert_eq!(saved.notes[0].comment, "Inserted comment");
        let expected = if inline || expanded {
            "unsaved"
        } else {
            "Example note"
        };
        assert_eq!(saved.notes[1].comment, expected);
        assert_eq!(saved.notes[1].origin.as_ref().unwrap().id, original);
        assert!(saved.notes[1].resolved);
        assert_eq!(saved.notes[1].path, Path::new("moved.txt"));
    }
}

#[gpui::test]
fn external_resolution_only_discards_a_newly_hidden_panel_edit(cx: &mut gpui::TestAppContext) {
    for override_resolution in [false, true] {
        let (upstream, checkout) = remote_review_checkout();
        let (_data, view, cx) = open_with(&checkout, fixture(upstream.path()), cx);
        open_remote_review(cx);
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                if override_resolution {
                    v.resolve_note(0, cx);
                    v.resolve_note(0, cx);
                }
                v.resolved_slide.set_animated(false, false);
                v.edit_note(0, false, w, cx);
                v.set_field(v.ui.note.clone(), "unsaved", w, cx);
            })
        });
        fs::write(upstream.path().join("resolved"), "").unwrap();
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(!v.resolved_slide.is_open());
            assert_eq!(v.state.notes[0].resolved, !override_resolution);
            assert_eq!(v.state.notes[0].comment, "Example note");
            assert_eq!(v.draft.is_some(), override_resolution);
            assert!(v.toasts.ids().is_empty());
        });
    }
}

#[gpui::test]
fn external_refresh_validates_a_moved_inline_draft_in_the_provider_file(
    cx: &mut gpui::TestAppContext,
) {
    for (contents, keep) in [
        ("first\nsecond\n", true),
        ("first\nchanged context\n", false),
        ("first\nsecond\nfirst\nsecond\n", false),
    ] {
        let (upstream, checkout) = remote_review_checkout();
        let root = upstream.path();
        run(root, &["switch", "-q", "topic"]);
        fs::write(root.join("file00.txt"), "first\nsecond\n").unwrap();
        fs::write(root.join("duplicate.txt"), "first\nsecond\n").unwrap();
        fs::write(root.join("moved.txt"), contents).unwrap();
        commit(root, "possible comment locations");
        run(root, &["branch", "-f", "remote-topic", "topic"]);
        let (_data, view, cx) = open_with(&checkout, fixture(root), cx);
        open_remote_review(cx);
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.edit_note(0, true, w, cx);
                v.set_field(v.ui.note.clone(), "unsaved", w, cx);
                v.state.exclude = "*.txt".into();
                v.refilter(cx);
                assert_eq!(v.tree.matches(), [1]);
                v.collapsed.insert(2);
            })
        });
        // Only the provider position changes. The old file and a duplicate still exist.
        fs::write(root.join("moved-comment"), "").unwrap();
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.state.notes[0].path, Path::new("moved.txt"));
                assert_eq!(v.state.notes[0].comment, "Example note");
                assert_eq!(v.draft.is_some(), keep);
                if keep {
                    assert_eq!(v.inline_draft, v.anchors[0]);
                    assert!(v.draft_row.is_some());
                    assert_eq!(v.ui.note.read(cx).value().as_str(), "unsaved");
                    assert_eq!(v.tree.matches(), [2]);
                    v.cancel_note(w, cx);
                }
                assert!(v.tree.matches().is_empty() && v.rows.is_empty());
            })
        });
    }
}

#[gpui::test]
fn external_refresh_discards_a_new_inline_draft_in_a_filtered_file(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = remote_review_checkout();
    let root = upstream.path();
    run(root, &["switch", "-q", "topic"]);
    fs::write(root.join("file00.txt"), "first\nsecond\n").unwrap();
    commit(root, "unique selection");
    run(root, &["branch", "-f", "remote-topic", "topic"]);
    let (_data, view, cx) = open_with(&checkout, fixture(root), cx);
    open_remote_review(cx);
    notes::start_inline_note(&view, cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.state.exclude = "file00.txt".into();
            v.refilter(cx);
            assert!(v.shown.is_empty() && v.draft_row.is_some());
            v.refresh(cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).inline_draft.is_some()));

    // External refresh installs the comparison without a preview tree.
    fs::write(root.join("other.txt"), "diff").unwrap();
    commit(root, "advance source");
    run(root, &["branch", "-f", "remote-topic", "topic"]);
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.draft.is_none() && v.inline_draft.is_none() && v.draft_row.is_none());
        assert!(v.note_file.is_none());
        assert_eq!(v.tree.matches(), [1]);
        assert_eq!(v.state.notes.len(), 1);
        assert_eq!(v.state.notes[0].comment, "Example note");
    });
}

#[gpui::test]
fn external_refresh_timeout_and_cancellation_leave_editing_available(
    cx: &mut gpui::TestAppContext,
) {
    let (upstream, checkout) = remote_review_checkout();
    let (data, view, cx) = open_with(&checkout, fixture(upstream.path()), cx);
    open_remote_review(cx);
    for timeout in [true, false] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.edit_note(0, false, w, cx);
                assert_eq!(v.ui.note.read(cx).value().as_str(), "Example note");
                v.set_field(v.ui.note.clone(), "unsaved", w, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                if timeout {
                    v.refresh_with_budget(
                        crate::viewer::ToastOrigin::UserAction,
                        std::time::Duration::ZERO,
                        cx,
                    );
                } else {
                    v.refresh(cx);
                }
                notes::assert_refresh_blocks_notes(v, w, cx);
                if !timeout {
                    v.open_external(w, cx);
                    v.dismiss_picker(w, cx);
                }
            })
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert!(v.can_edit_notes());
            assert_eq!(v.draft.as_ref().unwrap().0, Some(0));
            assert_eq!(v.ui.note.read(cx).value().as_str(), "unsaved");
            assert_eq!(v.state.notes[0].comment, "Example note");
            if timeout {
                assert!(!v.toasts.ids().is_empty());
            }
        });
        assert_eq!(
            State::load(data.path()).unwrap().notes[0].comment,
            "Example note"
        );
        cx.update(|w, cx| view.update(cx, |v, cx| v.cancel_note(w, cx)));
    }
}

#[gpui::test]
fn external_latest_follows_the_remote_without_pinning_the_review(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = remote_review_checkout();
    let local = checkout.path();
    let refs = git::git(local, &["show-ref", "--head"]).unwrap();
    let (_data, view, cx) = open_with(&checkout, fixture(upstream.path()), cx);
    open_remote_review(cx);
    for (side, branch, subject) in [
        (RefSide::Source, "origin/remote-topic", "changes"),
        (RefSide::Target, "origin/main", "base"),
    ] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                assert_eq!(v.revision_labels(side), (branch, None));
                v.pick_revision(PickerKind::Branch(side), w, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                let picker = v.picker.as_ref().unwrap();
                let branches = &picker.branches;
                assert_eq!(branches[picker.results[picker.selected]].name, branch);
                let current: Vec<_> = branches
                    .iter()
                    .filter(|b| side.is_current_branch(&v.review, b))
                    .map(|b| b.name.as_str())
                    .collect();
                assert_eq!(current, [branch]);
                v.dismiss_picker(w, cx);
            })
        });
        for click in [false, true] {
            cx.update(|w, cx| {
                view.update(cx, |v, cx| v.pick_revision(PickerKind::Commit(side), w, cx))
            });
            cx.run_until_parked();
            cx.update(|_, cx| {
                let v = view.read(cx);
                let picker = v.picker.as_ref().unwrap();
                assert_eq!(picker.commits[0].subject, subject);
                assert!(
                    picker
                        .commits
                        .iter()
                        .all(|commit| commit.subject != "local only")
                );
                assert!(picker.actions.latest.is_some());
            });
            cx.simulate_input("Latest");
            cx.run_until_parked();
            advance_animation(cx, 250);
            let row = cx.debug_bounds("latest-0").unwrap();
            if click {
                cx.simulate_click(row.center(), Default::default());
            } else {
                cx.simulate_keystrokes("enter");
            }
            cx.run_until_parked();
            cx.update(|_, cx| {
                let v = view.read(cx);
                assert!(v.picker.is_none() && v.session.is_some());
                assert_eq!(v.revision_labels(side), (branch, None));
                assert!(!v.review.pins.exact());
                assert!(v.anchors[0].is_some());
            });
        }
    }
    assert_eq!(git::git(local, &["show-ref", "--head"]).unwrap(), refs);
}

#[gpui::test]
fn external_history_preserves_manual_pins_at_the_tip(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = remote_review_checkout();
    let origin = upstream.path();
    run(origin, &["switch", "-q", "remote-topic"]);
    run(origin, &["commit", "--allow-empty", "-qm", "new tip"]);
    run(origin, &["switch", "-q", "main"]);
    let (_data, view, cx) = open_with(&checkout, fixture(origin), cx);
    open_remote_review(cx);
    let reviewed = cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_revision(PickerKind::Commit(RefSide::Source), w, cx);
            v.review.head.clone()
        })
    });
    cx.run_until_parked();
    cx.simulate_input(&reviewed);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let refresh = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
    };
    run(origin, &["commit", "--allow-empty", "-qm", "target moved"]);
    let target = String::from_utf8(git::git(origin, &["rev-parse", "main"]).unwrap()).unwrap();
    refresh(cx);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.session.is_none());
        assert_eq!(v.review.head, reviewed);
        assert_eq!(v.review.pins.source.as_ref(), Some(&reviewed));
        assert_eq!(v.revision_labels(RefSide::Target), ("origin/main", None));
        assert_eq!(v.review.base, target.trim());
    });
    // A force-push back to a manual pin must not turn it into Latest.
    run(origin, &["branch", "-f", "remote-topic", "topic"]);
    refresh(cx);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.review.head, reviewed);
        assert_eq!(
            v.revision_labels(RefSide::Source),
            ("origin/remote-topic", Some(reviewed.as_str()))
        );
        assert!(v.review.pins.exact());
    });
}

#[gpui::test]
fn external_refresh_keeps_the_reading_position_after_a_new_snapshot(cx: &mut gpui::TestAppContext) {
    let (upstream, checkout) = remote_review_checkout();
    let root = upstream.path();
    run(root, &["switch", "-q", "topic"]);
    let body = (0..250).map(|i| format!("row {i}\n")).collect::<String>();
    let update = |body: &str| {
        fs::write(root.join("file01.txt"), body).unwrap();
        commit(root, "update review");
        run(root, &["branch", "-f", "remote-topic", "topic"]);
    };
    update(&body);
    let (_data, view, cx) = open_with(&checkout, fixture(root), cx);
    open_remote_review(cx);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let row = v
                .rows
                .iter()
                .position(|r| {
                    matches!(
                        r,
                        crate::viewer::Row::Code(1, Some(100), _)
                            | crate::viewer::Row::Code(1, _, Some(100))
                    )
                })
                .unwrap();
            v.scroll.scroll_to(gpui::ListOffset {
                item_ix: row,
                offset_in_item: px(3.),
            });
            cx.notify();
        })
    });
    cx.run_until_parked();
    update(&format!("prefix\n{body}"));
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.session.is_some());
        let top = v.scroll.logical_scroll_top();
        assert_eq!(top.offset_in_item, px(3.));
        assert!(matches!(
            v.rows[top.item_ix],
            crate::viewer::Row::Code(1, Some(101), _) | crate::viewer::Row::Code(1, _, Some(101))
        ));
    });
}

#[gpui::test]
fn external_picker_separates_reviewed_commits_from_moving_remote_heads(
    cx: &mut gpui::TestAppContext,
) {
    let (upstream, checkout) = remote_review_checkout();
    let origin = upstream.path();
    let (_data, view, cx) = open_with(&checkout, fixture(origin), cx);
    open_remote_review(cx);
    let (source, base) = cx.update(|_, cx| {
        let review = &view.read(cx).review;
        (review.head.clone(), review.base.clone())
    });
    let refresh = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
        cx.run_until_parked();
    };
    let open = |cx: &mut gpui::VisualTestContext, side| {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| v.pick_revision(PickerKind::Commit(side), w, cx))
        });
        cx.run_until_parked();
    };
    let advance = |branch, subject| {
        run(origin, &["switch", "-q", branch]);
        run(origin, &["commit", "--allow-empty", "-qm", subject]);
        run(origin, &["switch", "-q", "main"]);
    };
    open(cx, RefSide::Source);
    advance("remote-topic", "source advanced");
    advance("main", "target advanced");
    refresh(cx);
    assert!(cx.update(|_, cx| view.read(cx).picker.is_none()));
    for (side, reviewed, subject) in [
        (RefSide::Target, &base, "target advanced"),
        (RefSide::Source, &source, "source advanced"),
    ] {
        open(cx, side);
        for query in ["Latest", ""] {
            cx.update(|w, cx| {
                let field = view.read(cx).ui.commits.clone();
                field.update(cx, |state, cx| state.set_value(query, w, cx));
            });
            cx.run_until_parked();
        }
        cx.update(|_, cx| {
            let v = view.read(cx);
            assert_eq!(v.review.head, source);
            assert_eq!(v.review.base, base);
            assert_eq!(v.revision_labels(side).1, Some(reviewed.as_str()));
            let p = v.picker.as_ref().unwrap();
            assert_eq!(p.commits[0].subject, subject);
            assert!(p.actions.latest.is_some());
            assert_eq!(&p.commits[p.results[p.selected]].sha, reviewed);
            assert_eq!(
                p.commits
                    .iter()
                    .filter(|c| c.sha == p.commits[0].sha)
                    .count(),
                1
            );
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
    }
    open(cx, RefSide::Source);
    cx.simulate_input("Latest");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    let advanced = cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.session.is_none());
        assert_ne!(v.review.head, source);
        assert_eq!(
            v.revision_labels(RefSide::Source),
            ("origin/remote-topic", None)
        );
        assert_eq!(v.review.pins.target.as_ref(), Some(&base));
        v.review.head.clone()
    });
    advance("remote-topic", "next source");
    advance("main", "next target");
    refresh(cx);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_ne!(v.review.head, advanced);
        assert_eq!(v.review.pins.target.as_ref(), Some(&base));
        assert_eq!(v.review.base, base);
    });
    open(cx, RefSide::Target);
    cx.simulate_input("Latest");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.review.pins.exact());
        assert_eq!(v.revision_labels(RefSide::Target), ("origin/main", None));
    });
    run(origin, &["branch", "-D", "remote-topic"]);
    refresh(cx);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.error.contains("origin/remote-topic"), "{}", v.error);
        assert_eq!(v.review.source, "origin/remote-topic");
    });
    open_remote_review(cx);
    open(cx, RefSide::Source);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.revision_labels(RefSide::Source).1, Some(source.as_str()));
        let p = v.picker.as_ref().unwrap();
        assert!(p.actions.latest.is_none());
        assert_eq!(p.commits[0].sha, source);
        assert!(p.commits.iter().all(|c| c.subject != "local only"));
    });
}

#[gpui::test]
fn review_opens_in_diff_with_chosen_checkout_and_refreshes_notes(cx: &mut gpui::TestAppContext) {
    let initial = panels::comparison(1);
    let checkout = panels::comparison(2);
    fs::write(checkout.path().join("file00.txt"), "first\nsecond\n").unwrap();
    commit(checkout.path(), "unique selection");
    run(
        checkout.path(),
        &[
            "remote",
            "add",
            "company",
            "git@example.invalid:group/repo.git",
        ],
    );
    // Route Git's SSH transport to this local fixture, including ls-remote.
    run(checkout.path(), &["branch", "remote-topic", "topic"]);
    let ssh = checkout.path().join("mock-ssh");
    fs::write(&ssh, "#!/bin/sh\nexec git upload-pack .\n").unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
    run(
        checkout.path(),
        &["config", "core.sshCommand", ssh.to_str().unwrap()],
    );
    run(checkout.path(), &["config", "ssh.variant", "ssh"]);
    let (data, view, cx) = open_with(&initial, fixture(checkout.path()), cx);
    cx.update(|_, cx| {
        view.update(cx, |v, _| {
            v.review_checkout = Some(checkout.path().into());
        })
    });
    cx.simulate_keystrokes("cmd-d");
    advance_animation(cx, WORKSPACE_MS);
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input(&format!("review:list?long={}", "a".repeat(200)));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert_eq!(
        cx.update(|_, cx| view.read(cx).picker.as_ref().unwrap().results.len()),
        2
    );
    cx.simulate_keystrokes("down");
    advance_animation(cx, 200);
    let button = cx.debug_bounds("Submit").unwrap().center();
    cx.simulate_click(button, Default::default());
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.picker.is_none() && !v.files.enabled && v.toasts.ids().is_empty());
        assert_eq!(v.session.as_ref().unwrap().target.number, 20);
        assert_eq!(v.review.source, "company/remote-topic");
        assert_eq!(v.review.target, "company/main");
        assert_ne!(v.review.base, v.review.head);
        assert_eq!(
            v.revision_labels(RefSide::Source),
            ("company/remote-topic", None)
        );
        assert_eq!(
            v.revision_labels(RefSide::Target).1,
            Some(v.review.head.as_str())
        );
        assert_eq!(
            v.review.root.canonicalize().unwrap(),
            checkout.path().canonicalize().unwrap()
        );
        assert!(v.anchors[0].is_some());
        assert_eq!(v.state.notes[0].comment, "Example note");
    });
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.edit_note(0, true, w, cx);
            v.set_field(v.ui.note.clone(), "work in progress", w, cx);
        })
    });
    run(checkout.path(), &["checkout", "-q", "topic"]);
    fs::write(checkout.path().join("unrelated"), "changed").unwrap();
    commit(checkout.path(), "advance the source");
    run(checkout.path(), &["branch", "-f", "remote-topic", "topic"]);
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.refresh(cx);
            notes::assert_refresh_blocks_notes(v, w, cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.can_edit_notes() && v.inline_draft.is_some());
        assert_eq!(v.draft.as_ref().unwrap().0, Some(0));
        assert_eq!(v.ui.note.read(cx).value().as_str(), "work in progress");
        assert_eq!(v.state.notes[0].comment, "Example note");
    });
    cx.update(|w, cx| view.update(cx, |v, cx| v.cancel_note(w, cx)));
    assert_eq!(
        State::load(data.path()).unwrap().notes[0].comment,
        "Example note"
    );
    for side in [RefSide::Source, RefSide::Target] {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| v.pick_revision(PickerKind::Commit(side), w, cx))
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                let picker = v.picker.as_ref().unwrap();
                assert!(picker.actions.latest.is_some());
                let selected = picker.results[picker.selected];
                if let Some(pin) = v.revision_labels(side).1 {
                    assert_eq!(picker.commits[selected].sha, pin);
                    assert_eq!(pin, v.review.head);
                } else {
                    assert_eq!(Some(selected), picker.actions.latest);
                    assert_eq!(picker.commits[0].sha, v.review.head);
                }
                v.dismiss_picker(w, cx);
            })
        });
    }
    // Warm the picker cache before the remote moves. Remote tip verification
    // must still query Git, and Refresh must expire the picker's listing.
    let picker_tip = |cx: &mut gpui::VisualTestContext| {
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                v.pick_revision(PickerKind::Branch(RefSide::Source), w, cx);
            })
        });
        cx.run_until_parked();
        cx.update(|w, cx| {
            view.update(cx, |v, cx| {
                let tip = v
                    .picker
                    .as_ref()
                    .unwrap()
                    .branches
                    .iter()
                    .find(|b| b.name == "company/remote-topic")
                    .unwrap()
                    .tip
                    .clone();
                v.dismiss_picker(w, cx);
                tip
            })
        })
    };
    let initial_tip = picker_tip(cx);
    assert_eq!(
        initial_tip,
        cx.update(|_, cx| view.read(cx).review.head.clone())
    );
    run(checkout.path(), &["branch", "-f", "remote-topic", "main"]);
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.resolve_note(0, cx);
            v.refresh(cx);
        })
    });
    cx.run_until_parked();
    assert_ne!(picker_tip(cx), initial_tip);
    let state = State::load(data.path()).unwrap();
    assert_eq!(state.notes.len(), 1);
    assert!(state.notes[0].resolved);
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(
            v.revision_labels(RefSide::Source).1,
            Some(v.review.head.as_str())
        );
    });
    fs::write(checkout.path().join("unavailable"), "").unwrap();
    cx.update(|_, cx| view.update(cx, |v, cx| v.refresh(cx)));
    cx.run_until_parked();
    assert_eq!(State::load(data.path()).unwrap().notes.len(), 1);
    fs::remove_file(checkout.path().join("unavailable")).unwrap();
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_panel(crate::viewer::Page::Notes, w, cx);
            v.resolved_slide.set_animated(true, false);
            v.panel_slide.finish();
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            let id = v.state.notes[0].origin.as_ref().unwrap().id.clone();
            v.delete_note(0, cx);
            assert!(
                State::load(data.path())
                    .unwrap()
                    .deleted_imports
                    .contains(&id)
            );
            assert_eq!(v.note_exits.len(), 1);
            v.refresh(cx);
        })
    });
    cx.run_until_parked();
    assert!(State::load(data.path()).unwrap().notes.is_empty());
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            assert!(v.note_exits.is_empty());
            v.close_panel(w, cx);
        })
    });
    cx.simulate_keystrokes("cmd-n");
    let missing = "review:missing";
    cx.simulate_input(missing);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert_eq!(v.session.as_ref().unwrap().target.number, 20);

        assert!(
            v.picker
                .as_ref()
                .unwrap()
                .review_error
                .as_ref()
                .unwrap()
                .contains("change")
        );
        assert_eq!(v.ui.quick.read(cx).value().as_str(), missing);
    });
    cx.simulate_keystrokes("escape cmd-n");
    cx.simulate_input("review:20");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).picker.is_none()
        && view.read(cx).session.as_ref().unwrap().target.number == 20));
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.open_external(w, cx);
            v.set_field(v.ui.quick.clone(), "review:19", w, cx);
            v.submit_review(None, cx);
            v.dismiss_picker(w, cx);
            assert!(v.review_busy());
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(!v.review_busy());
        assert!(v.picker.as_ref().unwrap().review_error.is_some());
    });
    cx.simulate_keystrokes("escape");
    cx.update(|w, cx| {
        view.update(cx, |v, cx| {
            v.pick_revision(PickerKind::Branch(RefSide::Source), w, cx);
            let topic = v
                .review
                .refs
                .iter()
                .position(|r| r.name == "topic")
                .unwrap();
            v.choose_result(topic, w, cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| view.read(cx).session.is_none()));
}
#[test]
fn imported_threads_follow_side_and_survive_local_changes() {
    let row = |n, text: &str| git::Line {
        kind: git::Kind::Context,
        old: Some(n),
        new: Some(n),
        text: text.into(),
        has_newline: true,
        tokens: vec![],
        base_tokens: None,
    };
    let review = git::Review {
        root: "repo".into(),
        source: "topic".into(),
        target: "main".into(),
        head: "a".repeat(40),
        base: "c".repeat(40),
        files: vec![git::File {
            path: "after.rs".into(),
            before: "before.rs".into(),
            status: 'R',
            lines: vec![row(1, "λ🙂x"), row(2, "second")],
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut state = State::default();
    let first = snapshot(&[("a", "edit me"), ("b", "delete me"), ("c", "update me")]);

    import_notes(
        &mut state,
        first.notes(&review, "fixture", &target(1), "Review 1"),
    );
    assert_eq!(state.notes.len(), 3);
    assert_eq!(state.notes[0].excerpt, "🙂");
    assert!(state.notes[0].attributed_comment().contains("reviewer"));
    state.notes[0].comment = "local".into();
    state.notes[0].resolved = true;
    state.notes[0].origin.as_mut().unwrap().local_resolution = true;
    state
        .deleted_imports
        .insert(state.notes.remove(1).origin.unwrap().id);
    let data = tempfile::tempdir().unwrap();
    state.save(data.path()).unwrap();
    let mut state = State::load(data.path()).unwrap();
    let next = snapshot(&[
        ("a", "changed"),
        ("b", "changed"),
        ("c", "updated"),
        ("d", "new reply"),
    ]);
    for expected_change in [true, false] {
        let changed = import_notes(
            &mut state,
            next.notes(&review, "fixture", &target(1), "Review 1"),
        );
        assert_eq!(changed, expected_change);
    }
    assert_eq!(state.notes.len(), 3);
    assert!(state.notes[0].resolved);
    assert_eq!(state.notes[0].comment, "local");
    assert_eq!(state.notes[1].comment, "updated");
    assert_eq!(state.notes[2].comment, "new reply");
    let reordered = snapshot(&[("d", "new reply"), ("c", "updated")]);
    assert!(import_notes(
        &mut state,
        reordered.notes(&review, "fixture", &target(1), "Review 1"),
    ));
    assert_eq!(state.notes[1].comment, "new reply");
    assert_eq!(state.notes[2].comment, "updated");
}

#[test]
fn profiles_import_once_in_either_order_without_rewriting_legacy_data() {
    use crate::shortcuts::Command as Key;
    use serde_json::json;
    let local = json!({"repo":"/repo","source":"topic","target":"main","rev":"a","path":"a.rs","side":"Source",
        "first":1,"last":1,"start_col":0,"end_col":1,"excerpt":"a","full_lines":["a"],"comment":"local","resolved":false});
    let mut imported = local.clone();
    let mut id = json!({"mr":{"repo":"group/repo","number":20},"thread":"t","comment":"c","checkout":"/repo"});
    imported["comment"] = json!("my edit");
    imported["origin"] = json!({"id":id,"author":"A","original":"incoming","local_resolution":true,"outdated":false});
    id["comment"] = json!("deleted");
    let legacy =
        json!({"theme":"Monokai","shortcuts":{"MergeRequest":"cmd-shift-n","Notes":"cmd-n"},
        "groups":[[{"MergeRequest":{"provider":"fixture","target":target(20)}},
            {"last_id":2,"named":[{"id":2,"name":"Private"}],"assignments":{"a.rs":2}}]],
        "notes":[local,imported],"deleted_imports":[id]})
        .to_string();
    for private_first in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Ziff");
        fs::create_dir_all(&root).unwrap();
        let path = root.join("review.json");
        fs::write(&path, &legacy).unwrap();
        let provider = Fixture {
            legacy_owner: true,
            repo: root.clone(),
        };
        let alternate = Fixture {
            legacy_owner: false,
            repo: root.clone(),
        };
        let other = load_profile(&root, Some(&alternate)).1.unwrap();
        assert_eq!(other.notes.len(), 1);
        assert!(other.groups.is_empty());
        assert!(other.deleted_imports.is_empty());
        assert!(
            !serde_json::to_string(&other.shortcuts)
                .unwrap()
                .contains("External")
        );
        let read = |private: bool| {
            load_profile(&root, private.then_some(&provider as &dyn ReviewProvider))
        };
        for private in [private_first, !private_first] {
            let (dir, state) = read(private);
            let mut state = state.unwrap();
            assert_eq!(state.theme, "Monokai");
            assert_eq!(state.notes[0].comment, "local");
            assert_eq!(state.shortcuts.hint(Key::Notes), "⌘N");
            assert_eq!(state.groups.is_empty(), !private);
            if private {
                state.shortcuts.enable(TestUi::default().command());
                assert_eq!(state.shortcuts.hint(Key::External), "⇧⌘N");
                assert_eq!(state.notes[1].comment, "my edit");
                assert_eq!(
                    state.notes[1].origin.as_ref().unwrap().id.provider,
                    "fixture"
                );
                assert_eq!(
                    state.deleted_imports.iter().next().unwrap().provider,
                    "fixture"
                );
            } else {
                assert_eq!(state.notes.len(), 1);
                assert!(state.deleted_imports.is_empty());
                assert!(
                    !serde_json::to_string(&state.shortcuts)
                        .unwrap()
                        .contains("External")
                );
            }
            let mut profile = crate::store::Profile::open(&dir, None, None);
            let review = git::Review {
                root: "/repo".into(),
                source: "topic".into(),
                target: "main".into(),
                ..Default::default()
            };
            profile
                .storage
                .activate(&mut profile.state, &review, None)
                .unwrap();
            profile.state.notes[0].comment = private.to_string();
            profile
                .storage
                .write(&mut profile.state, crate::store::Change::Notes)
                .unwrap();
        }
        for private in [true, false] {
            assert_eq!(
                read(private).1.unwrap().notes[0].comment,
                private.to_string()
            );
        }
        assert_eq!(fs::read_to_string(path).unwrap(), legacy);
    }
}

#[test]
fn invalid_legacy_state_starts_fresh_once() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Ziff");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("review.json"), "{").unwrap();
    let (dir, result) = load_profile(&root, None);
    assert_eq!(result.unwrap().theme, State::default().theme);
    assert!(dir.join("reviews.sqlite").is_file());
    fs::write(root.join("review.json"), r#"{"theme":"Monokai"}"#).unwrap();
    assert_eq!(
        load_profile(&root, None).1.unwrap().theme,
        State::default().theme
    );
}

#[test]
fn registering_a_command_honors_an_existing_user_binding() {
    use crate::shortcuts::{Bindings, Command as Key};
    let mut b: Bindings = serde_json::from_str(r#"{"Notes":"cmd-n"}"#).unwrap();
    b.enable(TestUi::default().command());
    assert!(b.hint(Key::External).is_empty());
    assert_eq!(b.hint(Key::Notes), "⌘N");
}

#[gpui::test]
fn shortcut_focus_and_conflicts_follow_the_enabled_commands(cx: &mut gpui::TestAppContext) {
    use crate::shortcuts::Command as Key;
    let repo = panels::comparison(1);
    let (_, view, cx) = open_with(&repo, fixture(repo.path()), cx);
    cx.update(|w, cx| view.update(cx, |v, cx| v.open_shortcuts(w, cx)));
    cx.simulate_keystrokes("down down down down enter");
    cx.update(|_, cx| {
        let panel = view.read(cx).shortcut_panel.as_ref().unwrap();
        assert_eq!(panel.capture, Some(Key::External));
        assert_eq!(panel.rows.len(), panel.commands.len());
    });
    cx.simulate_keystrokes("cmd-p");
    cx.update(|_, cx| {
        assert!(
            !view
                .read(cx)
                .shortcut_panel
                .as_ref()
                .unwrap()
                .error
                .is_empty()
        )
    });
    cx.simulate_keystrokes("cmd-shift-n escape cmd-shift-n");
    cx.update(|_, cx| {
        assert_eq!(
            view.read(cx).picker.as_ref().unwrap().kind,
            PickerKind::External
        )
    });
}

#[gpui::test]
fn abandoning_a_review_load_discards_late_results(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_, view, cx) = open_with(&repo, fixture(repo.path()), cx);
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("review:slow");
    cx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.submit_review(None, cx);
            assert!(v.review_busy());
            v.reload("topic".into(), "main".into(), cx);
        })
    });
    cx.run_until_parked();
    cx.update(|_, cx| {
        let v = view.read(cx);
        assert!(v.session.is_none() && v.review_load.is_none() && v.picker.is_none());
        assert!(v.toasts.ids().is_empty());
    });
}

#[test]
fn stale_positions_remain_resolved_and_deletions_are_namespaced() {
    let review = git::Review {
        root: "repo".into(),
        head: "a".repeat(40),
        base: "b".repeat(40),
        ..Default::default()
    };
    let mut snap = snapshot(&[("c", "old")]);
    snap.discussions.as_mut().unwrap()[0].outdated = true;
    let mut state = State::default();
    let notes = snap.notes(&review, "first", &target(1), "Review 1");
    assert!(notes[0].resolved && notes[0].locate(&review).is_none());
    state
        .deleted_imports
        .insert(notes[0].origin.as_ref().unwrap().id.clone());
    import_notes(&mut state, notes);
    import_notes(
        &mut state,
        snap.notes(&review, "second", &target(1), "Review 1"),
    );
    assert_eq!(state.notes.len(), 1);
    assert_eq!(
        state.notes[0].origin.as_ref().unwrap().id.provider,
        "second"
    );
}

#[gpui::test]
fn external_submit_cannot_confirm_replacement_choices(cx: &mut gpui::TestAppContext) {
    let repo = panels::comparison(1);
    let (_data, view, cx) = open_with(&repo, fixture(repo.path()), cx);
    cx.simulate_keystrokes("cmd-n");
    cx.simulate_input("review:list");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    advance_animation(cx, 200);
    let at = cx.debug_bounds("Submit").unwrap().center();
    stale::before_click(&view, cx, at, |v, _, cx| {
        let picker = v.picker.as_mut().unwrap();
        assert_eq!(picker.requests.len(), 2);
        picker.requests.reverse();
        picker.set_results(vec![0, 1]);
        cx.notify();
    });
    cx.update(|_, cx| {
        let v = view.read(cx);
        let p = v.picker.as_ref().unwrap();
        assert_eq!(p.requests[0].target.number, 20);
        assert!(v.review_load.is_none() && v.session.is_none() && p.review_error.is_none());
    });
}

#[test]
fn recovery_migrates_only_owned_imports_and_never_changes_legacy_data() {
    use serde_json::json;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Ziff");
    fs::create_dir_all(&root).unwrap();
    let path = root.join("review.json");
    let provider = Fixture {
        legacy_owner: true,
        repo: root.clone(),
    };
    let id = json!({"mr":{"repo":"group/repo","number":20},"thread":"t","comment":"c","checkout":"/repo"});
    let mut foreign = id.clone();
    foreign["provider"] = json!("different");
    let local = json!({"repo":"/repo","source":"topic","target":"main","rev":"a","path":"a.rs","side":"Source",
        "first":1,"last":1,"start_col":0,"end_col":1,"excerpt":"a","full_lines":["a"],"comment":"local","resolved":false});
    let mut imported = local.clone();
    imported["origin"] = json!({"id":id,"author":"A","original":"incoming","local_resolution":true,"outdated":false});
    let mut invalid = imported.clone();
    invalid["origin"]["id"] = foreign.clone();
    let mut deleted = id.clone();
    deleted["comment"] = json!("deleted");
    let legacy =
        json!({"notes":[local,invalid,imported],"deleted_imports":[foreign,deleted]}).to_string();
    fs::write(&path, &legacy).unwrap();
    let (dir, loaded) = load_profile(&root, Some(&provider));
    assert_eq!(loaded.unwrap().notes.len(), 2);
    assert!(dir.join("preferences.json").is_file());
    assert_eq!(fs::read_to_string(&path).unwrap(), legacy);
    let saved = load_profile(&root, Some(&provider)).1.unwrap();
    assert_eq!(saved.notes.len(), 2);
    assert!(saved.notes[0].origin.is_none());
    let origin = saved.notes[1].origin.as_ref().unwrap();
    assert_eq!(origin.id.provider, provider.id());
    assert_eq!(origin.label, provider.label(&origin.id.target));
    assert_eq!(saved.deleted_imports.len(), 1);
    assert_eq!(
        saved.deleted_imports.iter().next().unwrap().provider,
        provider.id()
    );
}
