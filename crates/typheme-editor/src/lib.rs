//! Toolkit-agnostic editor controller.

mod buffer;
mod diagnostic;
mod grapheme;
mod layout;
mod modeline;
mod selection;
mod session;
mod structure;
mod typst_isolate;
mod writing;

pub use buffer::Buffer;
pub use diagnostic::{Diagnostic, DiagnosticSeverity, ListedDiagnostic, list_diagnostics};
pub use layout::{
    LayoutEngine, LayoutProblem, ProblemKind, RasterPixmap, ShapedDoc, ShapedGlyph, ShapedLine,
    TextRect, VisualDirection,
};
pub use modeline::{DocumentSettings, TextDirection, parse_modeline};
pub use selection::{Affinity, Caret, Selection};
pub use session::{Edit, Session};
pub use structure::{Heading, Label, Reference, StructureIndex};
pub use typst_isolate::{IsolateKind, IsolateSpan, ltr_spans, with_ltr_isolates};
pub use writing::{Completion, DictionaryAvailability, SpellingIssue, completions, spellcheck};
