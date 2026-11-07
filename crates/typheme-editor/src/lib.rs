//! Toolkit-agnostic editor controller.

mod bracket_state;
mod buffer;
mod diagnostic;
mod grapheme;
mod layout;
mod modeline;
mod pairs;
mod search;
mod selection;
mod session;
mod structure;
mod typst_isolate;
mod view;
mod writing;

pub use buffer::Buffer;
pub use diagnostic::{Diagnostic, DiagnosticSeverity, ListedDiagnostic, list_diagnostics};
pub use layout::{
    FrameInput, LayoutEngine, LayoutProblem, ProblemKind, RasterPixmap, ShapedDoc, ShapedGlyph,
    ShapedLine, SourceLineSpan, TextRect, VisualDirection,
};
pub use modeline::{DocumentSettings, TextDirection, parse_modeline};
pub use pairs::{PairAction, pair_action};
pub use selection::{Affinity, Caret, Selection};
pub use session::{Edit, Session};
pub use structure::{Heading, Label, Reference, StructureIndex};
pub use typst_isolate::{IsolateKind, IsolateSpan, ltr_spans, with_ltr_isolates};
pub use writing::{
    Completion, DictionaryAvailability, SpellingIssue, accepted_insert, completions, spellcheck,
    symbol_completions,
};
