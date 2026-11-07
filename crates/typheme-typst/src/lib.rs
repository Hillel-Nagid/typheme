//! Typst compile boundary shared by the in-process spike and user-owned sidecar.

mod sidecar;
pub mod toolchain;

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use typst_embed::{PageImageOptions, Project, RenderEnvironment, render_page_images, render_pdf};

pub use sidecar::SidecarBackend;
pub use toolchain::{
    DiscoveryOptions, ToolchainError, ToolchainSource, TypstToolchain, discover, install_latest,
    latest_release_version, probe,
};

#[derive(Debug, Clone)]
pub struct CompileReq {
    pub source: String,
    pub generation: u64,
    pub assets: Vec<AssetFile>,
}

#[derive(Debug, Clone)]
pub struct ExportReq {
    pub source: String,
    pub dest: PathBuf,
    pub assets: Vec<AssetFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct PreviewEvent {
    pub generation: u64,
    pub pages: Vec<PagePixmap>,
    pub diagnostics: Vec<Diagnostic>,
    pub source_regions: Vec<SourceRegion>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagePixmap {
    pub width: u32,
    pub height: u32,
    pub png: Arc<[u8]>,
    /// Optional vector page for zoom-stable preview (sidecar SVG path).
    pub svg: Option<Arc<[u8]>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceRegion {
    pub start_char: usize,
    pub end_char: usize,
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, thiserror::Error)]
pub enum TypstError {
    #[error("Typst render failed: {0}")]
    Render(String),
    #[error("could not write export: {0}")]
    Io(#[from] std::io::Error),
    #[error("Typst process failed: {0}")]
    Process(String),
}

pub trait TypstBackend {
    fn compile_preview(&mut self, req: CompileReq) -> Result<PreviewEvent, TypstError>;
    fn export_pdf(&mut self, req: ExportReq) -> Result<PathBuf, TypstError>;
}

/// M0 renderer. The trait remains process-neutral so M1 can swap in a sidecar.
#[derive(Clone)]
pub struct InProcessBackend {
    environment: RenderEnvironment,
    pixels_per_point: f32,
}

impl std::fmt::Debug for InProcessBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InProcessBackend")
            .field("pixels_per_point", &self.pixels_per_point)
            .finish_non_exhaustive()
    }
}

impl Default for InProcessBackend {
    fn default() -> Self {
        Self {
            environment: RenderEnvironment::default(),
            pixels_per_point: 1.5,
        }
    }
}

impl TypstBackend for InProcessBackend {
    fn compile_preview(&mut self, req: CompileReq) -> Result<PreviewEvent, TypstError> {
        let project = project_with_assets(&req.source, req.assets)?;
        let artifact = render_page_images(
            &project,
            &self.environment,
            PageImageOptions::new(self.pixels_per_point),
        )
        .map_err(|error| TypstError::Render(error.to_string()))?;
        let pages: Vec<PagePixmap> = artifact
            .pages()
            .iter()
            .map(|page| PagePixmap {
                width: page.width(),
                height: page.height(),
                png: Arc::from(page.bytes()),
                svg: None,
            })
            .collect();
        let source_regions = approximate_source_regions(&req.source, &pages);
        Ok(PreviewEvent {
            generation: req.generation,
            pages,
            diagnostics: Vec::new(),
            source_regions,
        })
    }

    fn export_pdf(&mut self, req: ExportReq) -> Result<PathBuf, TypstError> {
        let project = project_with_assets(&req.source, req.assets)?;
        let artifact = render_pdf(&project, &self.environment)
            .map_err(|error| TypstError::Render(error.to_string()))?;
        std::fs::write(&req.dest, artifact.bytes())?;
        Ok(req.dest)
    }
}

fn project_with_assets(source: &str, assets: Vec<AssetFile>) -> Result<Project, TypstError> {
    let mut project = Project::builder("main.typ").source_file("main.typ", source);
    for asset in assets {
        project = project.file(asset.path, asset.bytes);
    }
    project
        .build()
        .map_err(|error| TypstError::Render(error.to_string()))
}

#[derive(Debug)]
pub enum ProductionBackend {
    Sidecar(SidecarBackend),
    InProcess(InProcessBackend),
}

impl ProductionBackend {
    pub fn discover(options: &DiscoveryOptions) -> Result<Self, ToolchainError> {
        match discover(options)? {
            Some(toolchain) => SidecarBackend::new(toolchain)
                .map(Self::Sidecar)
                .map_err(|error| ToolchainError::Sidecar(error.to_string())),
            None => Ok(Self::InProcess(InProcessBackend::default())),
        }
    }

    pub fn active_toolchain(&self) -> Option<&TypstToolchain> {
        match self {
            Self::Sidecar(backend) => Some(backend.toolchain()),
            Self::InProcess(_) => None,
        }
    }

    pub fn compile_preview_progressive(
        &mut self,
        req: CompileReq,
        on_partial: impl FnMut(PreviewEvent),
        mut keep_going: impl FnMut() -> bool,
    ) -> Result<PreviewEvent, TypstError> {
        if !keep_going() {
            return Err(TypstError::Process("compile superseded".into()));
        }
        match self {
            Self::Sidecar(backend) => {
                backend.compile_preview_progressive(req, on_partial, keep_going)
            }
            Self::InProcess(backend) => {
                let event = backend.compile_preview(req)?;
                Ok(event)
            }
        }
    }
}

impl TypstBackend for ProductionBackend {
    fn compile_preview(&mut self, req: CompileReq) -> Result<PreviewEvent, TypstError> {
        match self {
            Self::Sidecar(backend) => backend.compile_preview(req),
            Self::InProcess(backend) => backend.compile_preview(req),
        }
    }

    fn export_pdf(&mut self, req: ExportReq) -> Result<PathBuf, TypstError> {
        match self {
            Self::Sidecar(backend) => backend.export_pdf(req),
            Self::InProcess(backend) => backend.export_pdf(req),
        }
    }
}

pub(crate) fn approximate_source_regions(source: &str, pages: &[PagePixmap]) -> Vec<SourceRegion> {
    if pages.is_empty() {
        return Vec::new();
    }
    let mut starts = vec![0usize];
    for (offset, ch) in source.chars().enumerate() {
        if ch == '\n' {
            starts.push(offset + 1);
        }
    }
    let source_len = source.chars().count();
    starts
        .iter()
        .enumerate()
        .map(|(line, &start_char)| {
            let page = line * pages.len() / starts.len().max(1);
            let page = page.min(pages.len() - 1);
            let lines_on_page = starts.len().div_ceil(pages.len()).max(1);
            let line_on_page = line % lines_on_page;
            let page_height = pages[page].height as f32;
            let y = page_height * line_on_page as f32 / lines_on_page as f32;
            SourceRegion {
                start_char,
                end_char: starts.get(line + 1).copied().unwrap_or(source_len),
                page,
                x: 0.0,
                y,
                width: pages[page].width as f32,
                height: (page_height / lines_on_page as f32).max(1.0),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_pagebreak_produces_two_pages() {
        let mut backend = InProcessBackend::default();
        let event = backend
            .compile_preview(CompileReq {
                source: "Hello\n#pagebreak()\nWorld\n".into(),
                generation: 1,
                assets: Vec::new(),
            })
            .expect("compile");
        assert_eq!(
            event.pages.len(),
            2,
            "one #pagebreak() is two preview pages"
        );
    }

    #[test]
    fn compiles_typst_to_page_pixmap() {
        let mut backend = InProcessBackend::default();
        let event = backend
            .compile_preview(CompileReq {
                source: "= Hello\nשלום".into(),
                generation: 7,
                assets: Vec::new(),
            })
            .expect("compile");
        assert_eq!(event.generation, 7);
        assert!(!event.pages.is_empty());
        assert!(event.pages[0].png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(!event.source_regions.is_empty());
    }

    #[test]
    fn multipage_preview_is_not_truncated_at_six() {
        let mut backend = InProcessBackend::default();
        let mut source = String::from("#set page(height: 80pt, width: 160pt)\n");
        for page in 1..=8 {
            source.push_str(&format!("= Page {page}\n"));
            if page < 8 {
                source.push_str("#pagebreak()\n");
            }
        }
        let event = backend
            .compile_preview(CompileReq {
                source,
                generation: 9,
                assets: Vec::new(),
            })
            .expect("compile");
        assert!(
            event.pages.len() >= 8,
            "preview truncated at {}: expected at least 8 pages",
            event.pages.len()
        );
    }

    #[test]
    fn invalid_source_returns_render_error() {
        let mut backend = InProcessBackend::default();
        let error = backend
            .compile_preview(CompileReq {
                source: "#let =".into(),
                generation: 1,
                assets: Vec::new(),
            })
            .expect_err("invalid Typst should fail");
        assert!(matches!(error, TypstError::Render(_)));
    }

    #[test]
    fn exports_pdf_separately_from_preview() {
        let dest =
            std::env::temp_dir().join(format!("typheme-export-test-{}.pdf", std::process::id()));
        let mut backend = InProcessBackend::default();
        let path = backend
            .export_pdf(ExportReq {
                source: "= Export".into(),
                dest: dest.clone(),
                assets: Vec::new(),
            })
            .expect("PDF export");
        let bytes = std::fs::read(&path).expect("read PDF");
        assert!(bytes.starts_with(b"%PDF-"));
        let _ = std::fs::remove_file(dest);
    }
}
