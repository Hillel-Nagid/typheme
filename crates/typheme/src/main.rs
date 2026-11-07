//! Typheme — a native Typst writing app.
//!
//! The window, scrolling and chrome are Rune. The editor buffer, BiDi layout and
//! glyph raster stay on ropey + cosmic-text, and the preview stays a Typst pixmap.

mod app;
mod chrome;
mod document;
mod icon;
mod lsp;
mod prefs;
mod prefs_window;
#[cfg(test)]
mod profile;
mod shell;
mod view;

use std::path::PathBuf;

use rune::{App as RuneApp, AppSpec, WindowOptions, WindowSpec};

use crate::app::{App, is_openable_document};
use crate::prefs_window::{PrefsLink, PrefsWindow, install_prefs_link, prefs_view};
use crate::view::view;

fn main() {
    let mut args = std::env::args_os();
    let _ = args.next();
    if args.next().as_deref() == Some(std::ffi::OsStr::new("--lsp-bridge")) {
        if let Some(typst) = args.next()
            && let Err(error) = lsp::run_bridge(std::path::Path::new(&typst))
        {
            eprintln!("Typheme LSP bridge failed: {error}");
        }
        return;
    }
    let startup = args
        .next()
        .map(PathBuf::from)
        .filter(|path| is_openable_document(path));
    if !shell::claim_or_forward(startup.clone()) {
        return;
    }
    shell::start_listener();
    if let Some(path) = startup {
        // `App::boot` reads the process arguments. Rune must not treat the path as a flag.
        let _ = path;
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("typheme=info")),
        )
        .init();

    let spec = AppSpec {
        min_size: Some((560.0, 480.0)),
        setup: Some(App::setup),
        poll: Some(App::poll),
        on_key: Some(App::on_key),
        ..AppSpec::new("Typheme", (1280.0, 800.0), App::boot, view)
    };
    // Drop Rune's own reading of the document path; boot still sees process args.
    let mut rune = RuneApp::new(spec)
        .on_ime(App::on_ime)
        .on_window(icon::install)
        .args(std::iter::empty());
    let preferences = RuneApp::new(AppSpec {
        on_key: Some(PrefsWindow::on_key),
        ..AppSpec::new("Preferences", (880.0, 640.0), PrefsWindow::boot, prefs_view)
    })
    .on_close(PrefsWindow::on_close);
    let (handle, window) = rune.window(WindowSpec::from_app("preferences", preferences).options(
        WindowOptions {
            visible: false,
            min_size: Some((720.0, 480.0)),
            ..WindowOptions::default()
        },
    ));
    install_prefs_link(PrefsLink { handle, window });
    rune.run();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{should_autosave_to_disk, typing_updates_buffer_and_raster, version_is_newer};
    use typheme_preview::PreviewState;
    use typheme_typst::{
        CompileReq, DiscoveryOptions, ExportReq, InProcessBackend, SidecarBackend, TypstBackend,
        discover,
    };

    #[test]
    fn m0_exit_bilingual_edit_preview_freeze_pdf() {
        let mut document = crate::document::Document::from_text(crate::app::SAMPLE_TEXT, None);
        let end = document.session.buffer().len_chars();
        document.session.move_to(end, false);
        document.session.insert("\nעברית + English + $x<2$");

        let mut backend = InProcessBackend::default();
        let preview = backend
            .compile_preview(CompileReq {
                source: document.session.buffer().as_text(),
                generation: 1,
                assets: Vec::new(),
            })
            .expect("preview");
        let mut state = PreviewState::new();
        assert!(state.apply_compile(preview));
        assert!(!state.pages.is_empty());
        state.toggle_frozen();
        assert!(state.mode.is_frozen());

        let dest = std::env::temp_dir().join(format!("typheme-m0-exit-{}.pdf", std::process::id()));
        backend
            .export_pdf(ExportReq {
                source: document.session.buffer().as_text(),
                dest: dest.clone(),
                assets: Vec::new(),
            })
            .expect("PDF");
        assert!(std::fs::metadata(&dest).expect("PDF metadata").len() > 100);
        let _ = std::fs::remove_file(dest);
    }

    #[test]
    fn m1_real_toolchain_preview_frozen_and_pdf() {
        let Some(toolchain) = discover(&DiscoveryOptions::default()).expect("discovery") else {
            return;
        };
        let mut backend = SidecarBackend::new(toolchain).expect("sidecar");
        let first = backend
            .compile_preview(CompileReq {
                source: "= First\nשלום".into(),
                generation: 1,
                assets: Vec::new(),
            })
            .expect("first preview");
        let mut state = PreviewState::new();
        state.apply_compile(first);
        let held = state.pages[0].png.clone();
        state.toggle_frozen();
        let second = backend
            .compile_preview(CompileReq {
                source: "= Second\nעברית English".into(),
                generation: 2,
                assets: Vec::new(),
            })
            .expect("second preview");
        assert!(!state.apply_compile(second));
        assert_eq!(state.pages[0].png, held);

        let dest = std::env::temp_dir().join(format!("typheme-m1-real-{}.pdf", std::process::id()));
        backend
            .export_pdf(ExportReq {
                source: "= PDF\nשלום".into(),
                dest: dest.clone(),
                assets: Vec::new(),
            })
            .expect("real PDF");
        assert!(
            std::fs::read(&dest)
                .expect("read PDF")
                .starts_with(b"%PDF-")
        );
        let _ = std::fs::remove_file(dest);
    }

    #[test]
    fn directory_paths_are_not_openable_documents() {
        let cwd = std::env::current_dir().expect("cwd");
        assert!(!is_openable_document(&cwd));
        assert!(!is_openable_document(std::path::Path::new(".")));
        assert!(!is_openable_document(std::path::Path::new("readme.md")));
        let sample = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/bilingual-article.typ");
        assert!(
            is_openable_document(&sample),
            "expected sample typ file to be openable: {}",
            sample.display()
        );
    }

    #[test]
    fn autosave_targets_existing_paths_only() {
        assert!(should_autosave_to_disk(true, true));
        assert!(!should_autosave_to_disk(true, false));
        assert!(!should_autosave_to_disk(false, true));
        assert!(!should_autosave_to_disk(false, false));
    }

    #[test]
    fn newer_typst_versions_compare_numerically() {
        assert!(version_is_newer("0.13.1", "0.13.0"));
        assert!(!version_is_newer("0.12.0", "0.13.0"));
    }

    #[test]
    fn embedded_preview_resolves_pasted_image_assets() {
        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, 1, 1);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("PNG header");
            writer
                .write_image_data(&[0x0f, 0x5c, 0x61, 0xff])
                .expect("PNG pixel");
        }
        let mut backend = InProcessBackend::default();
        let event = backend
            .compile_preview(CompileReq {
                source: "#image(\"assets/pixel.png\", width: 12pt)".into(),
                generation: 1,
                assets: vec![typheme_typst::AssetFile {
                    path: "assets/pixel.png".into(),
                    bytes: png_bytes,
                }],
            })
            .expect("embedded asset preview");
        assert!(!event.pages.is_empty());
    }

    #[test]
    fn rune_editor_accepts_a_hebrew_keystroke() {
        typing_updates_buffer_and_raster();
    }
}
