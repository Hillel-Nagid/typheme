//! Typst backend. M0 may compile in-process; M1 must stay user-owned.

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct CompileReq {
    pub source: String,
    pub generation: u64,
}

#[derive(Debug, Clone)]
pub struct ExportReq {
    pub source: String,
    pub dest: PathBuf,
}

#[derive(Debug, Clone)]
pub struct PreviewEvent {
    pub generation: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum TypstError {
    #[error("Typst backend is not wired yet")]
    Unimplemented,
}

pub trait TypstBackend {
    fn compile_preview(&mut self, req: CompileReq) -> Result<PreviewEvent, TypstError>;
    fn export_pdf(&mut self, req: ExportReq) -> Result<PathBuf, TypstError>;
}

/// M0 stub. Real in-process crates land with M0.2 preview.
#[derive(Debug, Default)]
pub struct InProcessBackend;

impl TypstBackend for InProcessBackend {
    fn compile_preview(&mut self, req: CompileReq) -> Result<PreviewEvent, TypstError> {
        let _ = req;
        Err(TypstError::Unimplemented)
    }

    fn export_pdf(&mut self, req: ExportReq) -> Result<PathBuf, TypstError> {
        let _ = req;
        Err(TypstError::Unimplemented)
    }
}
