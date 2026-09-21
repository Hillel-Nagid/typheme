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

    fn write_source(&self, source: &str) -> Result<(), TypstError> {
        let temp = self.root.join("main.typ.tmp");
        fs::write(&temp, source.as_bytes())?;
        let target = self.root.join("main.typ");
        if target.exists() {
            fs::remove_file(&target)?;
        }
        fs::rename(temp, target)?;
        Ok(())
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
                "page-{0p}.png",
                "--format",
                "png",
                "--ppi",
                "108",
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
        for entry in fs::read_dir(&self.root)? {
            let path = entry?.path();
            if is_page_png(&path) {
                fs::remove_file(path)?;
            }
        }
        Ok(())
    }

    /// Wait until Typst finishes writing every page. Returning on the first PNG
    /// truncates long documents (e.g. summary.typ) to a partial page list.
    fn wait_for_pages(&mut self) -> Result<Vec<PagePixmap>, TypstError> {
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut last_count = 0usize;
        let mut stable_since = None::<Instant>;
        loop {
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
            if count > 0 {
                if count == last_count {
                    let since = stable_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= Duration::from_millis(250) {
                        return Ok(pages);
                    }
                } else {
                    last_count = count;
                    stable_since = None;
                }
            }
            if Instant::now() >= deadline {
                return Err(TypstError::Process(format!(
                    "Typst watch timed out waiting for page pixmaps (saw {last_count} pages)"
                )));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn compile_pages_once(&self) -> Result<Vec<PagePixmap>, TypstError> {
        let output = Command::new(&self.toolchain.executable)
            .current_dir(&self.root)
            .args([
                "compile",
                "main.typ",
                "page-{0p}.png",
                "--format",
                "png",
                "--ppi",
                "144",
                "--diagnostic-format",
                "short",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|error| {
                TypstError::Process(format!("could not start Typst compile: {error}"))
            })?;
        let _ = Command::new(&self.toolchain.executable)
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
            .stderr(Stdio::null())
            .status();
        let pages = read_pages(&self.root)?;
        if pages.is_empty() {
            return Err(TypstError::Process(if output.status.success() {
                "Typst compile produced no page pixmaps".into()
            } else {
                String::from_utf8_lossy(&output.stderr).into_owned()
            }));
        }
        Ok(pages)
    }
}

impl TypstBackend for SidecarBackend {
    fn compile_preview(&mut self, req: CompileReq) -> Result<PreviewEvent, TypstError> {
        self.clear_pages()?;
        self.write_assets(&req.assets)?;
        self.write_source(&req.source)?;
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
        self.write_assets(&req.assets)?;
        self.write_source(&req.source)?;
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

impl Drop for SidecarBackend {
    fn drop(&mut self) {
        if let Some(child) = &mut self.watcher {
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
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn read_pages(root: &Path) -> Result<Vec<PagePixmap>, TypstError> {
    let mut paths: Vec<PathBuf> = fs::read_dir(root)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_page_png(path))
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let png = fs::read(&path)?;
            let (width, height) = png_dimensions(&png)
                .ok_or_else(|| TypstError::Process("Typst produced an invalid PNG page".into()))?;
            let svg = path
                .with_extension("svg")
                .exists()
                .then(|| fs::read(path.with_extension("svg")).ok())
                .flatten()
                .map(Arc::from);
            Ok(PagePixmap {
                width,
                height,
                png: Arc::from(png),
                svg,
            })
        })
        .collect()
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
    }
}
