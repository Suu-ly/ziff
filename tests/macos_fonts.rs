// GPUI's simulated windows use NoopTextSystem. Check bundled fonts against the
// actual macOS text backend on the main thread without creating a visible window.
#[path = "../src/fonts.rs"]
mod fonts;

#[path = "../src/menus.rs"]
mod menus;

fn check_native_menus(cx: &mut gpui::App, external: Option<&'static str>) {
    menus::set_menus(cx, external);
    let app =
        objc2_app_kit::NSApplication::sharedApplication(objc2::MainThreadMarker::new().unwrap());
    let main = app.mainMenu().expect("AppKit menu bar");
    let sections = (0..main.numberOfItems())
        .filter_map(|i| main.itemAtIndex(i)?.submenu())
        .collect::<Vec<_>>();
    for (title, mut expected) in [
        (
            "Ziff",
            vec![
                "About Ziff",
                "Settings…",
                "Shortcuts…",
                "Hide Ziff",
                "Quit Ziff",
            ],
        ),
        (
            "Edit",
            vec![
                "Undo",
                "Redo",
                "Cut",
                "Copy",
                "Paste",
                "Paste and Match Style",
                "Delete",
                "Select All",
            ],
        ),
        (
            "View",
            vec![
                "Toggle Diff / File View",
                "Toggle File Sidebar",
                "Toggle Review Notes",
                "Zoom In",
                "Zoom Out",
                "Actual Size",
            ],
        ),
        (
            "Review",
            vec![
                "Quick Open Changed File…",
                "Find…",
                "Next Match",
                "Previous Match",
            ],
        ),
    ] {
        if title == "Review" && external.is_some() {
            expected.insert(1, "Open Review…");
        }
        let menu = sections
            .iter()
            .find(|m| m.title().to_string() == title)
            .unwrap_or_else(|| panic!("missing {title} menu"));
        let items = (0..menu.numberOfItems())
            .filter_map(|i| menu.itemAtIndex(i))
            .filter(|item| !item.isSeparatorItem())
            .map(|item| item.title().to_string())
            .collect::<Vec<_>>();
        assert_eq!(items, expected, "{title} menu order");
    }
    println!("AppKit installed the Ziff, Edit, View and Review menus");
}
fn main() {
    gpui::Application::headless().run(|cx| {
        fonts::register(cx).expect("register the viewer's fonts");
        let families = fonts::code_families(cx);
        assert!(families.contains(&fonts::DEFAULT_CODE));
        let text = cx.text_system();
        let installed = text.all_font_names();
        // GPUI test windows simulate glyph widths. Measure each preview line
        // against the content width of a normal 360-point Settings panel.
        for &family in &families {
            let id = text.resolve_font(&gpui::font(family));
            // The line number gutter uses the advance of zero for every digit.
            let digit = text.ch_advance(id, gpui::px(10.)).unwrap();
            for ch in '1'..='9' {
                let width = text.advance(id, gpui::px(10.), ch).unwrap().width;
                assert_eq!(width, digit, "{family} has uneven digit widths");
            }
            for line in fonts::CODE_SAMPLE.lines() {
                let width = line
                    .chars()
                    .map(|ch| text.advance(id, gpui::px(12.), ch).unwrap().width)
                    .fold(gpui::px(0.), |total, width| total + width);
                assert!(width <= gpui::px(288.), "{family} {line:?} spans {width:?}");
            }
        }
        for name in families
            .into_iter()
            .chain([fonts::InterfaceFont::GoogleSans.family()])
        {
            assert!(
                installed.iter().any(|family| family == name),
                "missing {name}"
            );
            let id = text.resolve_font(&gpui::font(name));
            assert_eq!(text.get_font_for_id(id).unwrap().family.as_ref(), name);
        }
        let weights = [
            gpui::FontWeight::NORMAL,
            gpui::FontWeight::MEDIUM,
            gpui::FontWeight::SEMIBOLD,
        ];
        for face in fonts::InterfaceFont::ALL {
            let ids = weights.map(|weight| {
                let mut face = gpui::font(face.family());
                face.weight = weight;
                text.resolve_font(&face)
            });
            if face != fonts::InterfaceFont::System {
                assert_eq!(
                    text.get_font_for_id(ids[0]).unwrap().family.as_ref(),
                    face.family()
                );
                assert_ne!(ids[0], ids[1], "{} regular and medium", face.label());
                assert_ne!(ids[1], ids[2], "{} medium and semibold", face.label());
                assert_ne!(ids[0], ids[2], "Google Sans regular and semibold");
            }
            // Exercise the two UI weights at the compact file tree size
            // against the real macOS font backend.
            for id in [ids[0], ids[1]] {
                for ch in ['A', 'g', '…'] {
                    let bounds = text.typographic_bounds(id, gpui::px(12.), ch).unwrap();
                    assert!(
                        bounds.size.height <= gpui::px(16.),
                        "{} {ch}: {bounds:?}",
                        face.label()
                    );
                    assert!(text.advance(id, gpui::px(12.), ch).unwrap().width > gpui::px(0.));
                }
            }
            for id in ids {
                let cap = text.cap_height(id, gpui::px(13.));
                assert!(
                    cap > gpui::px(7.) && cap < gpui::px(13.),
                    "{} cap height {cap:?}",
                    face.label()
                );
            }
            println!("{} resolved at regular, medium and semibold", face.label());
        }
        check_native_menus(cx, None);
        check_native_menus(cx, Some("Open Review"));
        cx.quit();
    });
}
