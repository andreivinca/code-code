//! Opening files from the project's Explorer on a scripted machine.

use super::*;

const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="15"/></svg>"#;

fn explorer(files: &[(&str, &[u8])], cx: &mut TestAppContext) -> Fixture {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    for (name, bytes) in files {
        std::fs::write(project.dir.join(name), bytes).unwrap();
    }
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.open_page("explorer", cx);
    fixture
}

/// The Explorer of the solution in the folder `web`, from its list of threads.
fn solution_explorer(cx: &mut TestAppContext) -> Fixture {
    let fixture = Fixture::for_navigation(cx);
    let path = fixture.machine.home().join("web").join("Web.sln");
    let project = fixture.runtime.block_on(async { fixture.machine.connect().await.unwrap().0.call(calls::open_project(path)).await.unwrap() });
    fixture.ask(Ask::Project { machine: fixture.profile.id.clone(), project }, cx);
    fixture.tap(destination("explorer"), cx);
    fixture.wait("explorer-web", false, cx);
    fixture
}

/// A solution's project is no folder on the disk: its row has an id, and no path.
#[gpui_kit::test]
fn a_solution_s_project_opens_its_files_and_back_returns_to_the_solution(cx: &mut TestAppContext) {
    let fixture = solution_explorer(cx);
    fixture.tap("explorer-web", cx);
    fixture.wait("explorer-package.json", false, cx);
    let listed = fixture.machine.calls("list_files");
    fixture.tap("refresh-explorer", cx);
    fixture.wait_until("the project listed again", || fixture.machine.calls("list_files") > listed, cx);
    fixture.tap("explorer-package.json", cx);
    fixture.wait("file-lines", false, cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-package.json", false, cx);
    fixture.tap("back", cx);
    fixture.wait("explorer-web", false, cx);
}

#[gpui_kit::test]
fn a_solution_s_project_on_an_older_machine_says_to_update_it(cx: &mut TestAppContext) {
    let fixture = solution_explorer(cx);
    fixture.machine.ignore_row_ids();
    fixture.tap("explorer-web", cx);
    fixture.wait("explorer-failed", false, cx);
    assert!(fixture.shows(&"explorer-web".into(), cx));
}

#[gpui_kit::test]
fn jumps_show_the_requested_source_location_and_back_returns_to_the_explorer(cx: &mut TestAppContext) {
    let source = "0123456789\n".repeat(150);
    let fixture = explorer(&[("jump.md", source.as_bytes())], cx);
    let path = fixture.the_project_named(PROJECT).dir.join("jump.md");
    let depth = fixture.screens(cx);
    for (count, line) in [(1, 120), (2, 14)] {
        fixture.wait_until("a navigation subscription", || fixture.machine.navigate(&path, line, 5), cx);
        fixture.wait_until("the requested file", || fixture.machine.calls("read_file") >= count, cx);
        fixture.wait("file-lines", false, cx);
        fixture.finish_page_entrance(cx);
        let cursor = fixture.phone.read_with(cx, |phone, cx| {
            let file = phone.screens.last().unwrap().view.clone().downcast::<file::FileScreen>().ok().unwrap();
            file.read(cx).cursor(cx)
        });
        assert_eq!(cursor, (line as u32 - 1, 4));
        assert_eq!(fixture.screens(cx), depth + 1);
    }
    fixture.tap("back", cx);
    fixture.wait("explorer-jump.md", false, cx);
    assert_eq!(fixture.screens(cx), depth);
    assert_eq!(fixture.machine.calls("Attach"), 0);
}

#[gpui_kit::test]
fn markdown_and_svg_open_rendered_and_switch_without_another_read(cx: &mut TestAppContext) {
    let fixture = explorer(&[("guide.MARKDOWN", b"# A title\n\nSome **text**"), ("icon.svg", SVG.as_bytes())], cx);
    for (row, preview) in [("explorer-guide.MARKDOWN", "file-markdown"), ("explorer-icon.svg", "file-image")] {
        fixture.tap(row, cx);
        fixture.wait(preview, false, cx);
        let reads = fixture.machine.calls("read_file");
        assert!(!fixture.shows(&"file-lines".into(), cx));
        fixture.tap("file-source", cx);
        fixture.wait("file-lines", false, cx);
        assert!(!fixture.shows(&preview.into(), cx));
        fixture.tap("file-preview", cx);
        fixture.wait(preview, false, cx);
        assert_eq!(fixture.machine.calls("read_file"), reads);
        fixture.tap("back", cx);
        fixture.wait(row, false, cx);
    }
}

#[gpui_kit::test]
fn markdown_loads_inline_pictures_once_from_the_machine(cx: &mut TestAppContext) {
    let guide = b"![Logo](logo.png)\n\n![Logo again](logo.png)\n\n![Icon](icon.svg)\n\n![Outside](../private.png)";
    let fixture = explorer(&[("intro.md", guide), ("icon.svg", SVG.as_bytes()), ("logo.png", IMAGE)], cx);
    fixture.tap("explorer-intro.md", cx);
    fixture.wait("file-markdown", false, cx);
    fixture.wait_until("both inline pictures", || fixture.machine.calls("read_file") >= 3, cx);
    fixture.tap("file-source", cx);
    fixture.tap("file-preview", cx);
    fixture.wait("file-markdown", false, cx);
    fixture.settle(cx);
    assert_eq!(fixture.machine.calls("read_file"), 3);
}

#[gpui_kit::test]
fn a_markdown_link_opens_a_sibling_file_and_back_returns_to_the_preview(cx: &mut TestAppContext) {
    let fixture = explorer(&[("links.md", b"[Open the diagram](diagram.svg#one)"), ("diagram.svg", SVG.as_bytes())], cx);
    fixture.tap("explorer-links.md", cx);
    fixture.wait("file-markdown", false, cx);
    fixture.finish_page_entrance(cx);
    let link = cx.update_window(fixture.window, |_, window, _| {
        let area = window.find("file-markdown").bounds();
        gpui_kit::point(area.left() + gpui_kit::px(36.), area.top() + gpui_kit::px(24.))
    }).unwrap();
    for event in tap_events(link) {
        cx.update_window(fixture.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
    }
    fixture.wait("file-image", false, cx);
    fixture.tap("back", cx);
    fixture.wait("file-markdown", false, cx);
    assert_eq!(fixture.machine.calls("read_file"), 2);
}

#[gpui_kit::test]
fn explorer_decodes_the_largest_frame_of_a_windows_icon(cx: &mut TestAppContext) {
    let bytes = include_bytes!("../../../../../assets/code-code.ico");
    let fixture = explorer(&[("code-code.ico", bytes)], cx);
    fixture.tap("explorer-code-code.ico", cx);
    fixture.wait("file-image", false, cx);
    fixture.finish_page_entrance(cx);
    assert!(!fixture.shows(&"image-error".into(), cx));
    assert_eq!(fixture.machine.calls("OpenFile"), 0);
    assert_eq!(fixture.machine.calls("read_file"), 1);

    cx.update(|cx| {
        let icon = code_code_touch_kit::file_image(std::path::Path::new("code-code.ico"), bytes.to_vec()).unwrap();
        let decoded = icon.to_image_data(cx.svg_renderer()).unwrap();
        assert_eq!(decoded.size(0), gpui_kit::size(256u32.into(), 256u32.into()));
        assert!(gpui_kit::ImageSource::from(std::sync::Arc::new(icon)).is_asset_cached(cx));
    });
    fixture.tap("back", cx);
    fixture.finish_page_entrance(cx);
    assert_eq!(fixture.machine.calls("Detach"), 0);
    assert_eq!(fixture.machine.calls("CloseDocument"), 0);
}

#[gpui_kit::test]
fn a_raster_file_zooms_around_the_center_without_another_read(cx: &mut TestAppContext) {
    let fixture = explorer(&[("logo.PNG", IMAGE)], cx);
    fixture.tap("explorer-logo.PNG", cx);
    fixture.wait("file-image", false, cx);
    fixture.finish_page_entrance(cx);
    let bounds = |cx: &mut TestAppContext| cx.update_window(fixture.window, |_, window, cx| {
        window.render_frame(cx);
        window.find("image-canvas").bounds()
    }).unwrap();
    let fit = bounds(cx);
    assert!(fit.size.width > gpui_kit::px(100.) && fit.size.height > gpui_kit::px(100.));
    fixture.pinch("file-image", 0.5, cx);
    assert_eq!(bounds(cx).size.width, fit.size.width * 1.5);
    fixture.pinch("file-image", -0.5, cx);
    assert_eq!(bounds(cx), fit);
    fixture.tap("image-more", cx);
    let large = bounds(cx);
    assert_eq!(large.size.width, fit.size.width * 2.);
    assert_eq!(large.size.height, fit.size.height * 2.);
    assert_eq!(large.center(), fit.center());
    fixture.scroll(TouchPhase::Started, 0., cx);
    fixture.scroll(TouchPhase::Moved, -42., cx);
    fixture.scroll(TouchPhase::Ended, 0., cx);
    assert!(bounds(cx).top() < large.top());
    fixture.tap("image-less", cx);
    assert_eq!(bounds(cx), fit);
    assert!(!fixture.shows(&"file-source".into(), cx));
    assert_eq!(fixture.machine.calls("read_file"), 1);
    fixture.tap("back", cx);
    fixture.wait("explorer-logo.PNG", false, cx);
}

#[gpui_kit::test]
fn changes_opens_the_current_picture_for_an_added_image(cx: &mut TestAppContext) {
    let fixture = explorer(&[("logo.png", IMAGE)], cx);
    fixture.tap(destination("changes"), cx);
    fixture.tap("change-1", cx);
    fixture.wait("file-image", false, cx);
    assert_eq!(fixture.machine.calls("read_file"), 1);
    fixture.tap("back", cx);
    fixture.wait("change-1", false, cx);
}

#[gpui_kit::test]
fn an_invalid_svg_can_still_be_read_as_source(cx: &mut TestAppContext) {
    let fixture = explorer(&[("broken.svg", b"<svg")], cx);
    fixture.tap("explorer-broken.svg", cx);
    fixture.wait("image-error", false, cx);
    fixture.tap("file-source", cx);
    fixture.wait("file-lines", false, cx);
}

#[gpui_kit::test]
fn an_html_file_opens_in_the_browser_only_when_asked(cx: &mut TestAppContext) {
    let fixture = explorer(&[("page.htm", b"<p>Phone preview</p>")], cx);
    fixture.tap("explorer-page.htm", cx);
    fixture.wait("file-lines", false, cx);
    assert!(cx.opened_url().is_none());
    fixture.tap("file-browser", cx);
    assert!(cx.opened_url().unwrap().starts_with("http://127.0.0.1:"));
    assert_eq!(fixture.machine.calls("read_file"), 1);
}

#[gpui_kit::test]
fn a_binary_link_saves_the_original_bytes_only_when_asked(cx: &mut TestAppContext) {
    let fixture = Fixture::for_navigation(cx);
    let project = fixture.the_project_named(PROJECT);
    let source = project.dir.join("RevoSignIn.apk");
    let bytes = b"PK\x03\x04\x00\xff\r\n";
    std::fs::write(&source, bytes).unwrap();
    fixture.ask(Ask::File {
        machine: fixture.profile.id.clone(),
        target: Some(crate::tools::Target::project(project)),
        path: source.to_string_lossy().into_owned(),
    }, cx);
    fixture.wait("save-file", false, cx);
    assert!(!cx.did_prompt_for_new_path());
    let reads = fixture.machine.calls("read_file");
    fixture.tap("save-file", cx);
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    let saved = fixture.home.path().join("copy.apk");
    cx.simulate_new_path_selection(|_| Some(saved.clone()));
    fixture.wait_until("the saved APK", || std::fs::read(&saved).is_ok_and(|copy| copy == bytes), cx);
    assert_eq!(fixture.machine.calls("read_file"), reads);
}

#[gpui_kit::test]
fn binary_detection_uses_the_contents_instead_of_the_suffix(cx: &mut TestAppContext) {
    let fixture = explorer(&[("artifact", b"abc\0def"), ("example.apk", b"plain text")], cx);
    fixture.tap("explorer-artifact", cx);
    fixture.wait("save-file", false, cx);
    fixture.tap("back", cx);
    fixture.tap("explorer-example.apk", cx);
    fixture.wait("file-lines", false, cx);
}
