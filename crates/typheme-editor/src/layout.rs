use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping};

/// Owns the cosmic-text font db and a reusable shaping buffer.
pub struct LayoutEngine {
    font_system: FontSystem,
    buffer: Buffer,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapedDoc {
    pub width: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub lines: Vec<ShapedLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapedLine {
    pub top: f32,
    pub height: f32,
    pub rtl: bool,
    pub glyphs: Vec<ShapedGlyph>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShapedGlyph {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub level: u8,
    pub start_char: usize,
    pub end_char: usize,
    pub cluster: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutProblem {
    pub line: usize,
    pub kind: ProblemKind,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemKind {
    OffCanvas,
    Overlap,
    ReversedLatin,
    MissingText,
}

impl LayoutEngine {
    pub fn new() -> Self {
        let mut font_system = FontSystem::new();
        let metrics = Metrics::relative(14.0, 1.4);
        let buffer = Buffer::new(&mut font_system, metrics);
        Self {
            font_system,
            buffer,
        }
    }

    pub fn shape(&mut self, text: &str, width: f32, font_size: f32) -> ShapedDoc {
        let metrics = Metrics::relative(font_size.max(1.0), 1.4);
        self.buffer.set_metrics(metrics);
        self.buffer.set_size(Some(width.max(1.0)), None);
        let attrs = Attrs::new().family(Family::Monospace);
        self.buffer
            .set_text(text, &attrs, Shaping::Advanced, None);
        self.buffer
            .shape_until_scroll(&mut self.font_system, false);

        let mut lines = Vec::new();
        for run in self.buffer.layout_runs() {
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            for glyph in run.glyphs {
                let cluster = run
                    .text
                    .get(glyph.start..glyph.end)
                    .unwrap_or("")
                    .to_string();
                let start_char = run.text[..glyph.start.min(run.text.len())]
                    .chars()
                    .count();
                let end_char = start_char + cluster.chars().count();
                glyphs.push(ShapedGlyph {
                    x: glyph.x,
                    y: run.line_top,
                    w: glyph.w,
                    level: glyph.level.number(),
                    start_char,
                    end_char,
                    cluster,
                });
            }
            lines.push(ShapedLine {
                top: run.line_top,
                height: run.line_height,
                rtl: run.rtl,
                glyphs,
            });
        }

        ShapedDoc {
            width,
            font_size,
            line_height: metrics.line_height,
            lines,
        }
    }
}

impl Default for LayoutEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ShapedDoc {
    pub fn has_rtl_glyph(&self) -> bool {
        self.lines
            .iter()
            .flat_map(|line| &line.glyphs)
            .any(|glyph| glyph.level % 2 == 1)
    }

    pub fn has_ltr_glyph(&self) -> bool {
        self.lines
            .iter()
            .flat_map(|line| &line.glyphs)
            .any(|glyph| glyph.level % 2 == 0 && !glyph.cluster.trim().is_empty())
    }

    pub fn paint_glyphs(&self) -> impl Iterator<Item = &ShapedGlyph> {
        self.lines.iter().flat_map(|line| line.glyphs.iter())
    }

    pub fn debug_dump(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "ShapedDoc width={:.1} font={:.1} lines={}\n",
            self.width,
            self.font_size,
            self.lines.len()
        ));
        for (i, line) in self.lines.iter().enumerate() {
            out.push_str(&format!(
                "line {i} rtl={} top={:.1} h={:.1} visual={:?}\n",
                line.rtl,
                line.top,
                line.height,
                line.visual_plaintext()
            ));
            for (gi, glyph) in line.glyphs.iter().enumerate() {
                out.push_str(&format!(
                    "  [{gi:02}] x={:7.1} w={:6.1} lvl={} {:?} chars={}..{}\n",
                    glyph.x,
                    glyph.w,
                    glyph.level,
                    glyph.cluster,
                    glyph.start_char,
                    glyph.end_char
                ));
            }
        }
        out
    }

    pub fn problems(&self) -> Vec<LayoutProblem> {
        let mut problems = Vec::new();
        for (line_i, line) in self.lines.iter().enumerate() {
            for glyph in &line.glyphs {
                if glyph.cluster.trim().is_empty() {
                    continue;
                }
                if glyph.x < -1.0 || glyph.x + glyph.w > self.width + 1.0 {
                    problems.push(LayoutProblem {
                        line: line_i,
                        kind: ProblemKind::OffCanvas,
                        detail: format!(
                            "cluster {:?} x={:.1} w={:.1} width={:.1}",
                            glyph.cluster, glyph.x, glyph.w, self.width
                        ),
                    });
                }
            }
            let mut by_x: Vec<&ShapedGlyph> = line
                .glyphs
                .iter()
                .filter(|g| !g.cluster.trim().is_empty() && g.w >= 0.5)
                .collect();
            by_x.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
            for pair in by_x.windows(2) {
                let a = pair[0];
                let b = pair[1];
                let overlap = (a.x + a.w) - b.x;
                if overlap > a.w.min(b.w) * 0.5 {
                    problems.push(LayoutProblem {
                        line: line_i,
                        kind: ProblemKind::Overlap,
                        detail: format!(
                            "{:?}@[{:.1}..{:.1}] overlaps {:?}@[{:.1}..{:.1}]",
                            a.cluster,
                            a.x,
                            a.x + a.w,
                            b.cluster,
                            b.x,
                            b.x + b.w
                        ),
                    });
                }
            }
            let visual = line.visual_plaintext();
            if visual.contains("relipmoc") && !visual.contains("compiler") {
                problems.push(LayoutProblem {
                    line: line_i,
                    kind: ProblemKind::ReversedLatin,
                    detail: format!("visual={visual:?}"),
                });
            }
        }
        problems
    }
}

impl ShapedLine {
    pub fn visual_plaintext(&self) -> String {
        let mut glyphs: Vec<&ShapedGlyph> = self.glyphs.iter().collect();
        glyphs.sort_by(|a, b| {
            a.x.partial_cmp(&b.x)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        glyphs.into_iter().map(|g| g.cluster.as_str()).collect()
    }

    pub fn contains_cluster_char(&self, ch: char) -> bool {
        self.glyphs.iter().any(|g| g.cluster.contains(ch))
    }

    pub fn xs_spelling(&self, target: &str) -> Option<Vec<f32>> {
        let mut glyphs: Vec<&ShapedGlyph> = self
            .glyphs
            .iter()
            .filter(|g| !g.cluster.is_empty())
            .collect();
        glyphs.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
        for start in 0..glyphs.len() {
            let mut built = String::new();
            let mut xs = Vec::new();
            for glyph in &glyphs[start..] {
                built.push_str(&glyph.cluster);
                xs.push(glyph.x);
                if built == target {
                    return Some(xs);
                }
                if !target.starts_with(&built) {
                    break;
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("../../../samples/bilingual-article.typ");
    const WIDTH: f32 = 640.0;

    fn shape_sample() -> ShapedDoc {
        let mut engine = LayoutEngine::new();
        engine.shape(SAMPLE, WIDTH, 14.0)
    }

    #[test]
    fn mixed_hebrew_english_produces_both_directions() {
        let mut engine = LayoutEngine::new();
        let doc = engine.shape("שלום hello $x$", WIDTH, 14.0);
        assert!(doc.has_rtl_glyph(), "Hebrew should produce odd BiDi levels");
        assert!(
            doc.has_ltr_glyph(),
            "Latin/math should produce even BiDi levels"
        );
    }

    #[test]
    fn bilingual_sample_keeps_hebrew_and_latin_on_canvas() {
        let doc = shape_sample();
        let dump = doc.debug_dump();
        let problems = doc.problems();
        assert!(
            problems.is_empty(),
            "layout problems: {problems:?}\n{dump}"
        );

        let joined: String = doc.lines.iter().map(ShapedLine::visual_plaintext).collect();
        assert!(
            doc.paint_glyphs().any(|g| g.cluster.contains('ש')),
            "title Hebrew missing\n{dump}"
        );
        assert!(
            doc.paint_glyphs().any(|g| g.cluster.contains('ה')),
            "body Hebrew missing\n{dump}"
        );
        assert!(
            joined.contains("compiler"),
            "English must read LTR on screen, not reversed\n{dump}"
        );
        assert!(
            !joined.contains("relipmoc"),
            "English was reversed\n{dump}"
        );
    }

    #[test]
    fn math_inside_hebrew_does_not_overlap_letters() {
        let doc = shape_sample();
        let dump = doc.debug_dump();
        let line = doc
            .lines
            .iter()
            .find(|line| {
                line.visual_plaintext().contains("a")
                    && line.contains_cluster_char('ה')
            })
            .expect("hebrew+math line");
        let math = line
            .glyphs
            .iter()
            .filter(|g| g.level % 2 == 0 && g.cluster.chars().any(|c| c.is_ascii_graphic()));
        let hebrew = line.glyphs.iter().filter(|g| g.level % 2 == 1);
        for latin in math {
            for he in hebrew.clone() {
                let overlap = (latin.x + latin.w).min(he.x + he.w) - latin.x.max(he.x);
                assert!(
                    overlap < 1.0,
                    "math {:?} overlaps Hebrew {:?}\n{dump}",
                    latin.cluster,
                    he.cluster
                );
            }
        }
    }
}
