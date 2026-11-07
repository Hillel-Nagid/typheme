use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::toolchain::TypstToolchain;
use crate::{
    AssetFile, CompileReq, ExportReq, PagePixmap, PreviewEvent, TypstBackend, TypstError,
    approximate_source_regions,
};

#[derive(Debug)]
pub struct SidecarBackend {
    toolchain: TypstToolchain,
    root: PathBuf,
    watcher: Option<Child>,
}

impl SidecarBackend {
    pub fn new(toolchain: TypstToolchain) -> Result<Self, TypstError> {
        let root = std::env::temp_dir().join(format!(
            "typheme-sidecar-{}-{}",
            std::process::id(),
            unique_suffix()
        ));
        fs::create_dir_all(&root)?;
        Ok(Self {
            toolchain,
            root,
            watcher: None,
        })
    }

    pub fn toolchain(&self) -> &TypstToolchain {
        &self.toolchain
    }

    fn write_source(&mut self, source: &str) -> Result<(), TypstError> {
        // `typst watch` keeps main.typ open. Deleting it and renaming a temp
        // file over the top fails on Windows, so the sidecar stays on the
        // first partial source (for example "Hello\n#p"). Release the watcher,
        // then overwrite the bytes in place.
        self.stop_watcher();
        let target = self.root.join("main.typ");
        overwrite_main_typ(&target, source)
    }

    fn stop_watcher(&mut self) {
        let Some(mut child) = self.watcher.take() else {
            return;
        };
        #[cfg(windows)]
        {
            let _ = Command::new("taskkill")
                .args(["/PID", &child.id().to_string(), "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        #[cfg(not(windows))]
        let _ = child.kill();
        let _ = child.wait();
    }

    fn write_assets(&self, assets: &[AssetFile]) -> Result<(), TypstError> {
        for asset in assets {
            let relative = Path::new(&asset.path);
            if relative.is_absolute()
                || relative
                    .components()
                    .any(|part| matches!(part, std::path::Component::ParentDir))
            {
                return Err(TypstError::Process(format!(
                    "invalid asset path {}",
                    asset.path
                )));
            }
            let target = self.root.join(relative);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(target, &asset.bytes)?;
        }
        Ok(())
    }

    fn ensure_watcher(&mut self) -> Result<(), TypstError> {
        if let Some(child) = &mut self.watcher
            && child.try_wait()?.is_none()
        {
            return Ok(());
        }
        let child = Command::new(&self.toolchain.executable)
            .current_dir(&self.root)
            .args([
                "watch",
                "main.typ",
                "page-{0p}.svg",
                "--format",
                "svg",
                "--diagnostic-format",
                "short",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                TypstError::Process(format!("could not start Typst watch: {error}"))
            })?;
        self.watcher = Some(child);
        Ok(())
    }

    fn clear_pages(&self) -> Result<(), TypstError> {
        for _ in 0..5 {
            let mut stuck = false;
            for entry in fs::read_dir(&self.root)? {
                let path = entry?.path();
                if (is_page_svg(&path) || is_page_png(&path)) && fs::remove_file(&path).is_err() {
                    stuck = true;
                }
            }
            if !stuck {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    }

    /// Wait until the first page file exists and its byte length has settled.
    /// Later pages are left for the full compile so a long document can show
    /// page 1 without waiting for the rest.
    fn wait_for_first_page(
        &mut self,
        deadline_in: Duration,
        keep_going: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<PagePixmap>, TypstError> {
        let deadline = Instant::now() + deadline_in;
        let mut last_len = 0usize;
        let mut stable_since = None::<Instant>;
        loop {
            if !keep_going() {
                return Err(TypstError::Process("compile superseded".into()));
            }
            if let Some(child) = &mut self.watcher
                && let Some(status) = child.try_wait()?
            {
                self.watcher = None;
                return Err(TypstError::Process(format!(
                    "Typst watch exited unexpectedly with {status}"
                )));
            }
            let pages = read_pages(&self.root)?;
            let len = pages
                .first()
                .map(|page| {
                    page.svg
                        .as_ref()
                        .map(|svg| svg.len())
                        .unwrap_or(page.png.len())
                })
                .unwrap_or(0);
            if len > 32 {
                if len == last_len {
                    let since = stable_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= Duration::from_millis(30) {
                        return Ok(vec![pages.into_iter().next().expect("first page")]);
                    }
                } else {
                    last_len = len;
                    stable_since = None;
                }
            }
            if Instant::now() >= deadline {
                return Err(TypstError::Process(format!(
                    "Typst watch timed out waiting for the first page (saw {last_len} bytes)"
                )));
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    /// Wait until at least `min_pages` exist and the count has been stable briefly.
    fn wait_for_min_pages(
        &mut self,
        min_pages: usize,
        stable_for: Duration,
        deadline_in: Duration,
        keep_going: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<PagePixmap>, TypstError> {
        let deadline = Instant::now() + deadline_in;
        let mut last_count = 0usize;
        let mut stable_since = None::<Instant>;
        loop {
            if !keep_going() {
                return Err(TypstError::Process("compile superseded".into()));
            }
            if let Some(child) = &mut self.watcher
                && let Some(status) = child.try_wait()?
            {
                self.watcher = None;
                return Err(TypstError::Process(format!(
                    "Typst watch exited unexpectedly with {status}"
                )));
            }
            let pages = read_pages(&self.root)?;
            let count = pages.len();
            if count >= min_pages {
                if count == last_count {
                    let since = stable_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= stable_for {
                        return Ok(pages);
                    }
                } else {
                    last_count = count;
                    stable_since = None;
                }
            }
            if Instant::now() >= deadline {
                if count >= min_pages {
                    return Ok(pages);
                }
                return Err(TypstError::Process(format!(
                    "Typst watch timed out waiting for page vectors (saw {last_count} pages)"
                )));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Wait until Typst finishes writing every page. Returning on the first page
    /// truncates long documents (e.g. summary.typ) to a partial page list.
    fn wait_for_pages(&mut self) -> Result<Vec<PagePixmap>, TypstError> {
        self.wait_for_min_pages(
            1,
            Duration::from_millis(120),
            Duration::from_secs(120),
            &mut || true,
        )
    }

    fn compile_pages_once(&self) -> Result<Vec<PagePixmap>, TypstError> {
        // SVG is the preview source of truth (zoom-stable, viewport-sized raster).
        let output = Command::new(&self.toolchain.executable)
            .current_dir(&self.root)
            .args([
                "compile",
                "main.typ",
                "page-{0p}.svg",
                "--format",
                "svg",
                "--diagnostic-format",
                "short",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|error| {
                TypstError::Process(format!("could not start Typst SVG compile: {error}"))
            })?;
        // Low-PPI PNG remains an optional decode fallback for tools without resvg.
        let _ = Command::new(&self.toolchain.executable)
            .current_dir(&self.root)
            .args([
                "compile",
                "main.typ",
                "page-{0p}.png",
                "--format",
                "png",
                "--ppi",
                "72",
                "--diagnostic-format",
                "short",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let pages = read_pages(&self.root)?;
        if pages.is_empty() {
            return Err(TypstError::Process(if output.status.success() {
                "Typst compile produced no page vectors".into()
            } else {
                String::from_utf8_lossy(&output.stderr).into_owned()
            }));
        }
        if pages
            .iter()
            .any(|page| page.svg.as_ref().is_none_or(|svg| svg.is_empty()))
        {
            return Err(TypstError::Process(
                "Typst compile produced pages without SVG payloads".into(),
            ));
        }
        Ok(pages)
    }
}

impl TypstBackend for SidecarBackend {
    fn compile_preview(&mut self, req: CompileReq) -> Result<PreviewEvent, TypstError> {
        self.write_source(&req.source)?;
        self.write_assets(&req.assets)?;
        self.clear_pages()?;
        // One-shot compile waits for every page; watch alone races and returns early.
        let pages = self.compile_pages_once().or_else(|error| {
            self.ensure_watcher()?;
            self.wait_for_pages().map_err(|wait_error| {
                TypstError::Process(format!("{error}; watch fallback: {wait_error}"))
            })
        })?;
        let source_regions = approximate_source_regions(&req.source, &pages);
        Ok(PreviewEvent {
            generation: req.generation,
            pages,
            diagnostics: Vec::new(),
            source_regions,
        })
    }

    fn export_pdf(&mut self, req: ExportReq) -> Result<PathBuf, TypstError> {
        self.write_source(&req.source)?;
        self.write_assets(&req.assets)?;
        let output = Command::new(&self.toolchain.executable)
            .current_dir(&self.root)
            .args(["compile", "main.typ"])
            .arg(&req.dest)
            .args(["--format", "pdf", "--diagnostic-format", "short"])
            .output()
            .map_err(|error| {
                TypstError::Process(format!("could not start Typst compile: {error}"))
            })?;
        if !output.status.success() {
            return Err(TypstError::Process(
                String::from_utf8_lossy(&output.stderr).into_owned(),
            ));
        }
        Ok(req.dest)
    }
}

impl SidecarBackend {
    /// Emit a first-page preview quickly, then a full page set when ready.
    pub fn compile_preview_progressive(
        &mut self,
        req: CompileReq,
        mut on_partial: impl FnMut(PreviewEvent),
        mut keep_going: impl FnMut() -> bool,
    ) -> Result<PreviewEvent, TypstError> {
        if !keep_going() {
            return Err(TypstError::Process("compile superseded".into()));
        }
        self.write_source(&req.source)?;
        self.write_assets(&req.assets)?;
        self.clear_pages()?;
        self.ensure_watcher()?;
        // Publish page 1 as soon as its file stops growing. Waiting for the
        // page *count* to settle held a long document on "Compiling preview…"
        // until Typst had written every page.
        match self.wait_for_first_page(Duration::from_secs(8), &mut keep_going) {
            Ok(pages) if !pages.is_empty() => {
                let source_regions = approximate_source_regions(&req.source, &pages);
                on_partial(PreviewEvent {
                    generation: req.generation,
                    pages,
                    diagnostics: Vec::new(),
                    source_regions,
                });
            }
            Err(error) if is_superseded(&error) => return Err(error),
            _ => {}
        }
        if !keep_going() {
            return Err(TypstError::Process("compile superseded".into()));
        }
        let pages = self.compile_pages_once().or_else(|error| {
            if !keep_going() {
                return Err(TypstError::Process("compile superseded".into()));
            }
            self.wait_for_min_pages(
                1,
                Duration::from_millis(120),
                Duration::from_secs(120),
                &mut keep_going,
            )
            .map_err(|wait_error| {
                if is_superseded(&wait_error) {
                    wait_error
                } else {
                    TypstError::Process(format!("{error}; watch fallback: {wait_error}"))
                }
            })
        })?;
        let source_regions = approximate_source_regions(&req.source, &pages);
        Ok(PreviewEvent {
            generation: req.generation,
            pages,
            diagnostics: Vec::new(),
            source_regions,
        })
    }
}

impl Drop for SidecarBackend {
    fn drop(&mut self) {
        self.stop_watcher();
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Replace `main.typ` in place. A delete-then-rename leaves the previous
/// bytes behind when the file is open, which is how a live compile got stuck
/// on `Hello\n#p`.
pub(crate) fn overwrite_main_typ(target: &Path, source: &str) -> Result<(), TypstError> {
    let mut last_error = None;
    for attempt in 0..10 {
        match fs::write(target, source.as_bytes()) {
            Ok(()) => {
                if fs::read_to_string(target).ok().as_deref() == Some(source) {
                    return Ok(());
                }
            }
            Err(error) => last_error = Some(error),
        }
        if attempt + 1 < 10 {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    Err(TypstError::Process(format!(
        "could not write {}: {}",
        target.display(),
        last_error
            .map(|error| error.to_string())
            .unwrap_or_else(|| "contents stayed stale".into())
    )))
}

fn read_pages(root: &Path) -> Result<Vec<PagePixmap>, TypstError> {
    let mut svg_paths: Vec<PathBuf> = fs::read_dir(root)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_page_svg(path))
        .collect();
    svg_paths.sort();
    if !svg_paths.is_empty() {
        return svg_paths
            .into_iter()
            .map(|path| {
                let svg = fs::read(&path)?;
                let (width, height) = svg_dimensions(&svg)
                    .or_else(|| {
                        fs::read(path.with_extension("png"))
                            .ok()
                            .and_then(|png| png_dimensions(&png))
                    })
                    .ok_or_else(|| {
                        TypstError::Process("Typst produced an SVG page without dimensions".into())
                    })?;
                let png = fs::read(path.with_extension("png"))
                    .map(Arc::from)
                    .unwrap_or_else(|_| Arc::from([]));
                Ok(PagePixmap {
                    width,
                    height,
                    png,
                    svg: Some(Arc::from(svg)),
                })
            })
            .collect();
    }

    let mut png_paths: Vec<PathBuf> = fs::read_dir(root)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_page_png(path))
        .collect();
    png_paths.sort();
    png_paths
        .into_iter()
        .map(|path| {
            let png = fs::read(&path)?;
            let (width, height) = png_dimensions(&png)
                .ok_or_else(|| TypstError::Process("Typst produced an invalid PNG page".into()))?;
            Ok(PagePixmap {
                width,
                height,
                png: Arc::from(png),
                svg: None,
            })
        })
        .collect()
}

fn is_page_svg(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("page-") && name.ends_with(".svg"))
}

fn is_page_png(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with("page-") && name.ends_with(".png"))
}

fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    (bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n")).then(|| {
        (
            u32::from_be_bytes(bytes[16..20].try_into().expect("four width bytes")),
            u32::from_be_bytes(bytes[20..24].try_into().expect("four height bytes")),
        )
    })
}

fn svg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()).ok()?;
    let size = tree.size();
    let width = size.width().round().max(1.0) as u32;
    let height = size.height().round().max(1.0) as u32;
    Some((width, height))
}

fn is_superseded(error: &TypstError) -> bool {
    matches!(error, TypstError::Process(message) if message == "compile superseded")
}

fn unique_suffix() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolchain::{ToolchainSource, probe};

    #[test]
    fn reads_png_dimensions() {
        let mut png = vec![0; 24];
        png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
        png[16..20].copy_from_slice(&640u32.to_be_bytes());
        png[20..24].copy_from_slice(&480u32.to_be_bytes());
        assert_eq!(png_dimensions(&png), Some((640, 480)));
    }

    #[test]
    fn installed_typst_sidecar_compiles_when_available() {
        let Some(path) = super::super::toolchain::path_candidates()
            .into_iter()
            .next()
        else {
            return;
        };
        let toolchain = probe(path, ToolchainSource::Path).expect("probe Typst");
        let mut backend = SidecarBackend::new(toolchain).expect("sidecar");
        let preview = backend
            .compile_preview(CompileReq {
                source: "= Sidecar\nשלום".into(),
                generation: 9,
                assets: Vec::new(),
            })
            .expect("sidecar preview");
        assert_eq!(preview.generation, 9);
        assert!(!preview.pages.is_empty());
        let page = &preview.pages[0];
        let svg = page.svg.as_ref().expect("svg payload");
        assert!(!svg.is_empty(), "svg bytes must be present");
        assert!(
            std::str::from_utf8(svg)
                .unwrap_or_default()
                .contains("<svg"),
            "svg payload should look like SVG"
        );
    }

    #[test]
    fn a_second_compile_keeps_hebrew_and_inline_math() {
        let Some(path) = super::super::toolchain::path_candidates()
            .into_iter()
            .next()
        else {
            return;
        };
        let toolchain = probe(path, ToolchainSource::Path).expect("probe Typst");
        let mut backend = SidecarBackend::new(toolchain).expect("sidecar");
        let _ = backend
            .compile_preview(CompileReq {
                source: "Hello\n".into(),
                generation: 1,
                assets: Vec::new(),
            })
            .expect("first page");
        let preview = backend
            .compile_preview_progressive(
                CompileReq {
                    source: "Hello\nשלום מה קורה\n$ alpha times beta = gamma $\nשלום שוב\n".into(),
                    generation: 2,
                    assets: Vec::new(),
                },
                |_| {},
                || true,
            )
            .expect("updated page");
        let svg = preview.pages[0].svg.as_ref().expect("svg");
        let text = std::str::from_utf8(svg).unwrap_or("");
        let rows = text.matches("transform=\"matrix").count();
        assert!(
            rows >= 3,
            "preview kept only the first line ({rows} positioned runs)"
        );
    }

    #[test]
    fn multipage_preview_is_not_truncated_at_six() {
        let Some(path) = super::super::toolchain::path_candidates()
            .into_iter()
            .next()
        else {
            return;
        };
        let toolchain = probe(path, ToolchainSource::Path).expect("probe Typst");
        let mut backend = SidecarBackend::new(toolchain).expect("sidecar");
        let mut source = String::from("#set page(height: 120pt, width: 200pt)\n");
        for page in 1..=8 {
            source.push_str(&format!("= Page {page}\nbody\n"));
            if page < 8 {
                source.push_str("#pagebreak()\n");
            }
        }
        let preview = backend
            .compile_preview(CompileReq {
                source,
                generation: 42,
                assets: Vec::new(),
            })
            .expect("8-page preview");
        assert!(
            preview.pages.len() >= 8,
            "preview truncated at {}: expected at least 8 pages",
            preview.pages.len()
        );
        assert!(
            preview
                .pages
                .iter()
                .all(|page| page.svg.as_ref().is_some_and(|svg| !svg.is_empty())),
            "every page should carry non-empty SVG"
        );
    }

    #[test]
    fn first_page_arrives_before_the_pagebreak_set() {
        let Some(path) = super::super::toolchain::path_candidates()
            .into_iter()
            .next()
        else {
            return;
        };
        let toolchain = probe(path, ToolchainSource::Path).expect("probe Typst");
        let mut backend = SidecarBackend::new(toolchain).expect("sidecar");
        let mut partial_pages = 0usize;
        let preview = backend
            .compile_preview_progressive(
                CompileReq {
                    source: "Hello\n#pagebreak()\nWorld\n".into(),
                    generation: 3,
                    assets: Vec::new(),
                },
                |event| partial_pages = event.pages.len(),
                || true,
            )
            .expect("two pages");
        assert_eq!(preview.pages.len(), 2, "#pagebreak() must yield two pages");
        assert_eq!(
            partial_pages, 1,
            "the first page must be published before the rest of the document"
        );
    }

    #[test]
    fn overwrite_replaces_a_partial_hash() {
        let root = std::env::temp_dir().join(format!(
            "typheme-partial-hash-{}-{}",
            std::process::id(),
            unique_suffix()
        ));
        fs::create_dir_all(&root).expect("temp dir");
        let target = root.join("main.typ");
        fs::write(&target, "Hello\n#p").expect("partial source");
        let held = fs::File::open(&target).expect("hold the file open");
        overwrite_main_typ(&target, "Hello\n#pagebreak()\nWorld\n").expect("overwrite");
        let written = fs::read_to_string(&target).expect("read source");
        drop(held);
        let _ = fs::remove_dir_all(&root);
        assert!(
            written.contains("#pagebreak()") && written.contains("World"),
            "compile source stopped at a partial #p: {written:?}"
        );
        assert!(
            !written.ends_with("#p"),
            "compile source stopped at a partial #p: {written:?}"
        );
    }

    #[test]
    fn compile_source_does_not_stop_at_a_partial_hash() {
        let Some(path) = super::super::toolchain::path_candidates()
            .into_iter()
            .next()
        else {
            return;
        };
        let toolchain = probe(path, ToolchainSource::Path).expect("probe Typst");
        let mut backend = SidecarBackend::new(toolchain).expect("sidecar");
        backend
            .compile_preview(CompileReq {
                source: "Hello\n".into(),
                generation: 1,
                assets: Vec::new(),
            })
            .expect("first page");
        backend.write_source("Hello\n#p").expect("partial source");
        let stuck = fs::read_to_string(backend.root.join("main.typ")).expect("partial read");
        assert!(
            stuck.ends_with("#p"),
            "setup should leave the sidecar on a partial #p, got {stuck:?}"
        );
        let full = "Hello\n#pagebreak()\nWorld\n";
        let preview = backend
            .compile_preview(CompileReq {
                source: full.into(),
                generation: 2,
                assets: Vec::new(),
            })
            .expect("second compile sees the full buffer");
        let written = fs::read_to_string(backend.root.join("main.typ")).expect("main.typ");
        assert!(
            written.contains("#pagebreak()") && written.contains("World"),
            "compile source stopped at a partial #p: {written:?}"
        );
        assert!(
            !written.ends_with("#p"),
            "compile source stopped at a partial #p: {written:?}"
        );
        assert_eq!(
            preview.pages.len(),
            2,
            "#pagebreak() in unsaved text is two pages, got {}",
            preview.pages.len()
        );
    }
}
