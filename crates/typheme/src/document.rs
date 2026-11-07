use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use typheme_editor::{DocumentSettings, Session, SpellingIssue, StructureIndex, parse_modeline};
use typheme_preview::PreviewState;
use typheme_typst::AssetFile;

static NEXT_DRAFT: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub session: Session,
    pub preview: PreviewState,
    pub draft_id: String,
    pub find: FindState,
    pub settings: DocumentSettings,
    pub structure: StructureIndex,
    pub spelling: Vec<SpellingIssue>,
    pub assets: Vec<AssetFile>,
}

impl Document {
    pub fn untitled() -> Self {
        Self {
            path: None,
            session: Session::new(),
            preview: PreviewState::new(),
            draft_id: new_draft_id(),
            find: FindState::default(),
            settings: DocumentSettings::default(),
            structure: StructureIndex::default(),
            spelling: Vec::new(),
            assets: Vec::new(),
        }
    }

    pub fn from_text(text: impl AsRef<str>, path: Option<PathBuf>) -> Self {
        let text = text.as_ref();
        Self {
            path,
            session: Session::from_text(text),
            preview: PreviewState::new(),
            draft_id: new_draft_id(),
            find: FindState::default(),
            settings: parse_modeline(text),
            structure: StructureIndex::parse(text),
            // Spellcheck stays off until Preferences enables it.
            spelling: Vec::new(),
            assets: Vec::new(),
        }
    }

    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        if !path.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a Typst file: {}", path.display()),
            ));
        }
        let bytes = std::fs::read(path)?;
        let text = String::from_utf8(bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Ok(Self::from_text(text, Some(path.to_path_buf())))
    }

    pub fn title(&self) -> String {
        let title = self
            .path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .unwrap_or("Untitled.typ");
        if self.session.buffer().is_dirty() {
            format!("• {title}")
        } else {
            title.to_owned()
        }
    }

    pub fn saved(&mut self, path: PathBuf) {
        self.path = Some(path);
        self.session.mark_clean();
        let _ = self.remove_draft();
    }

    pub fn update_find(&mut self, query: String) {
        self.find.query = query;
        self.recompute_find_matches();
        let caret = self.session.selection().caret_offset();
        self.find.current = self
            .find
            .matches
            .iter()
            .position(|range| range.end > caret)
            .unwrap_or(0)
            .min(self.find.matches.len().saturating_sub(1));
    }

    #[allow(dead_code)]
    pub fn refresh_settings(&mut self) {
        // The outline index is parsed off the UI thread. This stays on the key
        // path and only reads the modeline.
        let text = self.session.buffer().as_text();
        self.settings = parse_modeline(&text);
    }

    pub fn current_match(&self) -> Option<Range<usize>> {
        self.find.matches.get(self.find.current).cloned()
    }

    pub fn next_match(&mut self) -> Option<Range<usize>> {
        if self.find.matches.is_empty() {
            return None;
        }
        self.find.current = (self.find.current + 1) % self.find.matches.len();
        self.find.matches.get(self.find.current).cloned()
    }

    pub fn prev_match(&mut self) -> Option<Range<usize>> {
        if self.find.matches.is_empty() {
            return None;
        }
        self.find.current = if self.find.current == 0 {
            self.find.matches.len() - 1
        } else {
            self.find.current - 1
        };
        self.find.matches.get(self.find.current).cloned()
    }

    pub fn replace_current(&mut self, replacement: &str) -> bool {
        let Some(range) = self.find.matches.get(self.find.current).cloned() else {
            return false;
        };
        let matched = self.session.buffer().slice(range.clone());
        let query_ok = if self.find.case_sensitive {
            matched == self.find.query
        } else {
            matched.eq_ignore_ascii_case(&self.find.query)
        };
        if !query_ok {
            let query = self.find.query.clone();
            self.update_find(query);
            return false;
        }
        // Replace the exact matched span — avoid selection round-trips that can
        // leave stray characters when caret affinity / extras disagree.
        self.session
            .replace_range(range.start, range.end, replacement);
        let query = self.find.query.clone();
        self.update_find(query);
        true
    }

    fn recompute_find_matches(&mut self) {
        if self.find.query.is_empty() {
            self.find.matches.clear();
            self.find.current = 0;
            return;
        }
        self.find.matches = if self.find.case_sensitive {
            self.session.buffer().find_all(&self.find.query)
        } else {
            self.session
                .buffer()
                .find_all_case_insensitive(&self.find.query)
        };
    }

    #[allow(dead_code)]
    pub fn draft_payload(&self) -> DraftPayload {
        DraftPayload {
            id: self.draft_id.clone(),
            path: self.path.clone(),
            text: self.session.buffer().as_text(),
            assets: self.assets.clone(),
        }
    }

    pub fn add_image_asset(&mut self, png: Vec<u8>) -> String {
        let name = format!(
            "pasted-{:x}.png",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos())
        );
        let path = format!("assets/{name}");
        self.assets.push(AssetFile {
            path: path.clone(),
            bytes: png,
        });
        path
    }

    pub fn recover_drafts() -> io::Result<Vec<Self>> {
        let root = draft_root();
        if !root.exists() {
            return Ok(Vec::new());
        }
        let mut documents = Vec::new();
        for entry in std::fs::read_dir(root)? {
            let path = entry?.path();
            if path.extension().and_then(|value| value.to_str()) != Some("json") {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Ok(payload) = serde_json::from_slice::<DraftPayload>(&bytes) else {
                continue;
            };
            let mut document = Self::from_text(payload.text, payload.path);
            document.draft_id = payload.id;
            document.assets = payload.assets;
            document.session.mark_dirty();
            documents.push(document);
        }
        Ok(documents)
    }

    pub fn remove_draft(&self) -> io::Result<()> {
        let path = draft_root().join(format!("{}.json", self.draft_id));
        if path.exists() {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct FindState {
    pub open: bool,
    pub query: String,
    pub replacement: String,
    pub matches: Vec<Range<usize>>,
    pub current: usize,
    pub case_sensitive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DraftPayload {
    pub id: String,
    pub path: Option<PathBuf>,
    pub text: String,
    #[serde(default)]
    pub assets: Vec<AssetFile>,
}

impl DraftPayload {
    pub fn write(self) -> io::Result<()> {
        let root = draft_root();
        std::fs::create_dir_all(&root)?;
        let path = root.join(format!("{}.json", self.id));
        let temp = path.with_extension("json-saving");
        let bytes = serde_json::to_vec(&self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        std::fs::write(&temp, bytes)?;
        if path.exists() {
            std::fs::remove_file(&path)?;
        }
        std::fs::rename(temp, path)
    }
}

#[derive(Debug, Clone)]
pub struct SavePayload {
    pub path: PathBuf,
    pub text: String,
    pub assets: Vec<AssetFile>,
}

impl SavePayload {
    pub fn write(self) -> io::Result<PathBuf> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
            for asset in &self.assets {
                let target = parent.join(&asset.path);
                if let Some(asset_parent) = target.parent() {
                    std::fs::create_dir_all(asset_parent)?;
                }
                let temp = target.with_extension("asset-saving");
                std::fs::write(&temp, &asset.bytes)?;
                if target.exists() {
                    std::fs::remove_file(&target)?;
                }
                std::fs::rename(temp, target)?;
            }
        }
        let temp = self.path.with_extension("typheme-saving");
        let backup = self.path.with_extension("typheme-backup");
        std::fs::write(&temp, self.text.as_bytes())?;
        if self.path.exists() {
            let _ = std::fs::remove_file(&backup);
            std::fs::rename(&self.path, &backup)?;
        }
        if let Err(error) = std::fs::rename(&temp, &self.path) {
            if backup.exists() {
                let _ = std::fs::rename(&backup, &self.path);
            }
            let _ = std::fs::remove_file(&temp);
            return Err(error);
        }
        let _ = std::fs::remove_file(backup);
        Ok(self.path)
    }
}

fn new_draft_id() -> String {
    let sequence = NEXT_DRAFT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    format!("{nanos:x}-{sequence:x}")
}

fn draft_root() -> PathBuf {
    typheme_typst::toolchain::data_root()
        .join("Typheme")
        .join("drafts")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_rejects_directories() {
        let dir = std::env::temp_dir().join(format!("typheme-open-dir-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let err = Document::open(&dir).expect_err("directory must not open");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn utf8_document_round_trips_atomically() {
        let path =
            std::env::temp_dir().join(format!("typheme-document-test-{}.typ", std::process::id()));
        let mut document = Document::from_text("שלום hello", None);
        document.session.insert("!");
        let saved = SavePayload {
            path: path.clone(),
            text: document.session.buffer().as_text(),
            assets: Vec::new(),
        }
        .write()
        .expect("save document");
        document.saved(saved);
        let reopened = Document::open(&path).expect("open document");
        assert_eq!(reopened.session.buffer().as_text(), "!שלום hello");
        assert!(!document.session.buffer().is_dirty());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn find_and_replace_use_character_offsets() {
        let mut document = Document::from_text("שלום hello שלום", None);
        document.update_find("שלום".into());
        assert_eq!(document.find.matches, vec![0..4, 11..15]);
        assert!(document.replace_current("עברית"));
        assert_eq!(document.session.buffer().as_text(), "עברית hello שלום");
    }

    #[test]
    fn replace_section_three_does_not_leave_stray_chars() {
        let mut document = Document::from_text("= Section 3\nbody\n", None);
        document.update_find("Section 3".into());
        document.find.replacement = "Section Three".into();
        assert!(document.replace_current("Section Three"));
        assert_eq!(
            document.session.buffer().as_text(),
            "= Section Three\nbody\n"
        );
    }

    #[test]
    fn find_next_and_prev_wrap_and_select_current_first() {
        let mut document = Document::from_text("one two one", None);
        document.update_find("one".into());
        assert_eq!(document.current_match(), Some(0..3));
        assert_eq!(document.next_match(), Some(8..11));
        assert_eq!(document.next_match(), Some(0..3));
        assert_eq!(document.prev_match(), Some(8..11));
    }

    #[test]
    fn find_is_case_insensitive_by_default() {
        let mut document = Document::from_text("Hello HELLO hello", None);
        document.update_find("hello".into());
        assert_eq!(document.find.matches.len(), 3);
    }

    #[test]
    fn autosave_draft_recovers_and_cleans_up() {
        let mut document = Document::from_text("טיוטה draft", None);
        document.session.mark_dirty();
        let id = document.draft_id.clone();
        document.draft_payload().write().expect("write draft");
        let recovered = Document::recover_drafts()
            .expect("recover drafts")
            .into_iter()
            .find(|candidate| candidate.draft_id == id)
            .expect("saved draft");
        assert_eq!(recovered.session.buffer().as_text(), "טיוטה draft");
        assert!(recovered.session.buffer().is_dirty());
        document.remove_draft().expect("remove draft");
    }
}
