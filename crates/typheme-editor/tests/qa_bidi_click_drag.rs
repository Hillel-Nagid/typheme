use typheme_editor::{Affinity, Caret, LayoutEngine, Selection};

#[test]
fn empty_line_click_lands_on_empty_line_offset() {
    let mut engine = LayoutEngine::new();
    let text = "ab\n\ncd";
    let doc = engine.shape(text, 400.0, 14.0);
    assert!(
        doc.lines.len() >= 3,
        "expected >=3 visual lines, got {}\n{}",
        doc.lines.len(),
        doc.debug_dump()
    );
    let empty = &doc.lines[1];
    let y = empty.top + empty.height / 2.0;
    let caret = doc.hit_test(80.0, y);
    assert_eq!(
        caret.offset,
        3,
        "empty line click should land at offset 3, got {caret:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn past_eol_and_bol_differ_on_mixed_line() {
    let mut engine = LayoutEngine::new();
    let text = "שלום hello";
    let doc = engine.shape(text, 400.0, 14.0);
    let line = doc.lines.first().expect("line");
    let max_x = line.glyphs.iter().map(|g| g.x + g.w).fold(0.0f32, f32::max);
    let y = line.top + line.height / 2.0;
    let past = doc.hit_test(max_x + 250.0, y);
    let left = doc.hit_test(-100.0, y);
    assert_ne!(
        past.offset,
        left.offset,
        "past-EOL and past-BOL should differ; past={past:?} left={left:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn affinity_round_trip_latin_in_hebrew() {
    let mut engine = LayoutEngine::new();
    let doc = engine.shape("עבריתhelloעברית", 400.0, 14.0);
    let target = doc
        .paint_glyphs()
        .find(|g| g.cluster == "h")
        .expect("latin h");
    let caret = Caret::new(target.start_char, Affinity::After);
    let rect = doc.caret_rect(caret);
    let hit = doc.hit_test(rect.x, rect.y + rect.height / 2.0);
    assert_eq!(
        hit.offset,
        caret.offset,
        "round-trip failed caret={caret:?} hit={hit:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn full_line_bidi_selection_paint_covers_most_glyphs() {
    let mut engine = LayoutEngine::new();
    let text = "אבג hello דהו";
    let doc = engine.shape(text, 400.0, 14.0);
    let rects = doc.selection_rects(Selection::new(0, text.chars().count()));
    assert!(!rects.is_empty());
    let line = &doc.lines[0];
    let total_w: f32 = line.glyphs.iter().filter(|g| g.w > 0.0).map(|g| g.w).sum();
    let painted_w: f32 = rects.iter().map(|r| r.width).sum();
    assert!(
        painted_w + 1.0 >= total_w * 0.85,
        "selection missing paint painted={painted_w} total={total_w} rects={rects:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn vertical_move_on_soft_wrapped_mixed_line_keeps_rough_x() {
    let mut engine = LayoutEngine::new();
    let long = "שורה ארוכה עם English words that should wrap without reversing anything at all and more English padding words here please";
    let doc = engine.shape(long, 180.0, 14.0);
    assert!(
        doc.lines.len() >= 2,
        "expected soft wrap, got {} lines\n{}",
        doc.lines.len(),
        doc.debug_dump()
    );
    let y0 = doc.lines[0].top + doc.lines[0].height / 2.0;
    let start = doc.hit_test(40.0, y0);
    let next = doc.move_vertical(start, 1);
    let x0 = doc.caret_rect(start).x;
    let x1 = doc.caret_rect(next).x;
    assert!(
        (x0 - x1).abs() < 40.0,
        "vertical move lost sticky x: {x0} -> {x1} start={start:?} next={next:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn empty_doc_click_does_not_panic() {
    let mut engine = LayoutEngine::new();
    let doc = engine.shape("", 400.0, 14.0);
    let _ = doc.hit_test(10.0, 10.0);
}

#[test]
fn click_far_below_last_line_clamps_to_last_line() {
    let mut engine = LayoutEngine::new();
    let doc = engine.shape("שלום\nhello", 400.0, 14.0);
    let last = doc.lines.last().expect("line");
    let caret = doc.hit_test(20.0, last.top + 500.0);
    let on_last = doc.hit_test(20.0, last.top + last.height / 2.0);
    assert_eq!(
        caret.offset,
        on_last.offset,
        "far below should clamp to last line; far={caret:?} on_last={on_last:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn empty_line_between_hebrew_also_snaps_wrong() {
    let mut engine = LayoutEngine::new();
    let text = "שלום\n\nעולם";
    let doc = engine.shape(text, 400.0, 14.0);
    assert!(doc.lines.len() >= 3, "{}", doc.debug_dump());
    let empty = &doc.lines[1];
    let caret = doc.hit_test(50.0, empty.top + empty.height / 2.0);
    // After "שלום\n" = 5 chars (ש ל ו ם \n)
    assert_eq!(
        caret.offset,
        5,
        "Hebrew empty line click snapped wrong: {caret:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn selection_through_empty_line_still_has_rects_on_neighbors() {
    let mut engine = LayoutEngine::new();
    let text = "ab\n\ncd";
    let doc = engine.shape(text, 400.0, 14.0);
    let rects = doc.selection_rects(Selection::new(0, 6));
    // Should paint line0 and line2; empty middle may have zero width — neighbors must appear
    assert!(
        rects.len() >= 2,
        "selection across empty line should paint both non-empty lines; rects={rects:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn move_visual_onto_empty_line_exists() {
    let mut engine = LayoutEngine::new();
    let text = "ab\n\ncd";
    let doc = engine.shape(text, 400.0, 14.0);
    let start = doc.hit_test(4.0, doc.lines[0].top + 5.0);
    let mut caret = start;
    let mut saw_empty_offset = false;
    for _ in 0..20 {
        caret = doc.move_visual(caret, typheme_editor::VisualDirection::Right);
        if caret.offset == 3 {
            saw_empty_offset = true;
            break;
        }
    }
    assert!(
        saw_empty_offset,
        "arrowing Right from line0 never reached empty-line offset 3; last={caret:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn move_vertical_across_empty_lines() {
    let mut engine = LayoutEngine::new();
    let text = "ab\n\ncd";
    let doc = engine.shape(text, 400.0, 14.0);
    assert!(doc.lines.len() >= 3, "{}", doc.debug_dump());
    let start = doc.hit_test(4.0, doc.lines[0].top + 5.0);
    let mid = doc.move_vertical(start, 1);
    let end = doc.move_vertical(mid, 1);
    assert_eq!(
        mid.offset,
        3,
        "Down from line0 should land on empty line offset 3; start={start:?} mid={mid:?}\n{}",
        doc.debug_dump()
    );
    assert!(
        end.offset >= 4,
        "second Down should reach line2; mid={mid:?} end={end:?}\n{}",
        doc.debug_dump()
    );
    let back = doc.move_vertical(end, -1);
    assert_eq!(
        back.offset,
        3,
        "Up from line2 should hit empty line; end={end:?} back={back:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn empty_line_caret_rect_has_nonzero_height() {
    let mut engine = LayoutEngine::new();
    let doc = engine.shape("שלום\n\nעולם", 400.0, 14.0);
    let caret = Caret::new(5, Affinity::After);
    let rect = doc.caret_rect(caret);
    assert!(
        rect.height > 1.0,
        "empty-line caret must have line height for scroll-into-view; {rect:?}\n{}",
        doc.debug_dump()
    );
}

#[test]
fn vertical_goal_x_survives_blank_line_in_hebrew() {
    let mut engine = LayoutEngine::new();
    let text = "שלום\n\nעולם";
    let doc = engine.shape(text, 400.0, 14.0);
    let start = doc.hit_test(360.0, doc.lines[0].top + 5.0);
    let preferred_x = doc.caret_rect(start).x;
    let blank = doc.move_vertical_at(start, 1, preferred_x);
    let next = doc.move_vertical_at(blank, 1, preferred_x);
    assert_eq!(blank.offset, 5, "{}", doc.debug_dump());
    assert!(
        next.offset >= 6,
        "sticky visual column should reach the next Hebrew line; next={next:?}\n{}",
        doc.debug_dump()
    );
    let next_x = doc.caret_rect(next).x;
    assert!(
        (next_x - preferred_x).abs() < 12.0,
        "sticky X drifted: {preferred_x} -> {next_x}\n{}",
        doc.debug_dump()
    );
}
