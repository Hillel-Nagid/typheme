fn main() {
    use typheme_editor::{Affinity, Caret, LayoutEngine};
    let mut engine = LayoutEngine::new();
    let text = "שלום\n\nעולם\nabc\n\ndef";
    let doc = engine.shape(text, 400.0, 14.0);
    println!("lines={}", doc.lines.len());
    for (i, line) in doc.lines.iter().enumerate() {
        println!(
            "line{i}: start={} top={:.1} h={:.1} glyphs={} visual={:?}",
            line.start_char,
            line.top,
            line.height,
            line.glyphs.len(),
            line.visual_plaintext()
        );
    }
    let empty_off = {
        let chars: Vec<char> = text.chars().collect();
        let mut found = 0usize;
        for i in 0..chars.len().saturating_sub(1) {
            if chars[i] == '\n' && chars[i + 1] == '\n' {
                found = i + 1;
                break;
            }
        }
        found
    };
    println!("empty_off={empty_off}");
    let caret = Caret::new(empty_off, Affinity::After);
    let rect = doc.caret_rect(caret);
    println!(
        "caret_rect x={:.1} y={:.1} h={:.1}",
        rect.x, rect.y, rect.height
    );
    let down = doc.move_vertical(caret, 1);
    let up = doc.move_vertical(caret, -1);
    println!("down offset={} up offset={}", down.offset, up.offset);
    let mut c = caret;
    for step in 0..8 {
        let n = doc.move_vertical(c, 1);
        println!("step{step}: {} -> {}", c.offset, n.offset);
        if n.offset == c.offset {
            println!("STUCK");
            break;
        }
        c = n;
    }
}
