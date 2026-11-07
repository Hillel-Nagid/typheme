//! Timings for the three interactions that have to feel instant.
//!
//! Run `cargo test -p typheme --bin typheme snappy_profile -- --nocapture`.

use std::time::Instant;

use rune::{Env, Key, KeyEvent, Runtime};

use crate::app::App;
use crate::view::view;

pub struct SnappySample {
    /// Median of a warmed keystroke, including the view commit, in microseconds.
    pub typing_us: u128,
    /// Switching to the other tab and painting it, in microseconds.
    pub tab_us: u128,
    /// Toggling the theme and rebuilding the frame, in microseconds.
    pub theme_us: u128,
    /// In-process compile of the current buffer, including display math, in milliseconds.
    pub preview_ms: u128,
    pub preview_pages: usize,
}

pub fn sample_snappy() -> SnappySample {
    let typing_us = time_typing();
    let tab_us = time_tab();
    let theme_us = time_theme();
    let (preview_ms, preview_pages) = time_preview();
    SnappySample {
        typing_us,
        tab_us,
        theme_us,
        preview_ms,
        preview_pages,
    }
}

fn runtime() -> Runtime<App> {
    let mut runtime = Runtime::new(
        App::fixture(),
        view,
        (1200.0, 800.0),
        Env {
            system_dark: false,
            scale: 1.0,
        },
    );
    runtime.on_key = Some(App::on_key);
    runtime.frame(0.0);
    runtime
}

fn time_typing() -> u128 {
    let mut runtime = runtime();
    let type_one = |runtime: &mut Runtime<App>| {
        runtime.key(KeyEvent {
            key: Key::Text("a".into()),
            mods: rune::Mods::default(),
        });
        runtime.frame(0.0);
    };
    type_one(&mut runtime);
    let mut samples = Vec::new();
    for _ in 0..12 {
        let started = Instant::now();
        type_one(&mut runtime);
        samples.push(started.elapsed().as_micros());
    }
    median(&mut samples)
}

fn time_tab() -> u128 {
    let mut runtime = runtime();
    runtime.update(|app, tx| app.run_command(typheme_ui::Command::New, tx));
    runtime.frame(0.0);
    // Let the first preview land so the timed switch is a tab change, not a first raster.
    std::thread::sleep(std::time::Duration::from_millis(80));
    runtime.frame(0.0);
    let started = Instant::now();
    runtime.update(|app, _| app.select_tab(0));
    runtime.frame(0.0);
    started.elapsed().as_micros()
}

fn time_editor_paint() -> u128 {
    let mut runtime = runtime();
    runtime.frame(0.0);
    runtime.update(|app, _| {
        app.editor.set_scale(2.0);
        app.editor.set_viewport(0.0, 1400.0, 900.0);
    });
    runtime.frame(0.0);
    let mut samples = Vec::new();
    for _ in 0..4 {
        let started = Instant::now();
        runtime.update(|app, _| app.toggle_theme());
        samples.push(started.elapsed().as_micros());
    }
    median(&mut samples)
}

fn time_page_raster() -> u128 {
    use std::sync::Arc;
    use typheme_preview::FollowMode;
    use typheme_typst::{CompileReq, InProcessBackend, TypstBackend};
    use typheme_ui::PreviewModel;
    let source = "Hello\nשלום מה קורה\n$ alpha times beta = gamma $\nשלום שוב\n";
    let event = InProcessBackend::default()
        .compile_preview(CompileReq {
            source: source.to_owned(),
            generation: 1,
            assets: Vec::new(),
        })
        .expect("hebrew math preview");
    let page = &event.pages[0];
    let mut model = PreviewModel::new();
    model.set_device_scale(2.0);
    model.set_viewport(0.0, 640.0, 800.0);
    model.set_pages(
        1,
        &[(
            page.width,
            page.height,
            Arc::clone(&page.png),
            page.svg.clone(),
        )],
        &[],
        None,
        FollowMode::Live,
    );
    let first = model.page_rgba(0).expect("page");
    eprintln!(
        "png_page {}x{} ink_rows={}",
        first.0,
        first.1,
        ink_rows(&first.2, first.0)
    );
    if let Ok(svg) = std::fs::read("/tmp/hello-math.svg") {
        let started = Instant::now();
        let raster = typheme_ui::preview_model::rasterize_svg(&svg, 1190, 1684).expect("svg page");
        eprintln!(
            "svg_raster_us={} size={}x{} ink_rows={}",
            started.elapsed().as_micros(),
            raster.0,
            raster.1,
            ink_rows(&raster.2, raster.0)
        );
    }
    model.zoom_actual();
    let started = Instant::now();
    let raster = model.page_rgba(0).expect("zoomed page");
    let elapsed = started.elapsed().as_micros();
    eprintln!("page_raster_us={elapsed} zoomed={}x{}", raster.0, raster.1);
    elapsed
}

fn ink_rows(rgba: &[u8], width: u32) -> usize {
    let width = width as usize;
    rgba.chunks(width * 4)
        .filter(|row| row.chunks(4).any(|px| px[0] < 200 && px[3] > 0))
        .count()
}

fn time_theme() -> u128 {
    let mut runtime = runtime();
    let toggle = |runtime: &mut Runtime<App>| {
        runtime.update(|app, _| app.toggle_theme());
        runtime.frame(0.0);
    };
    toggle(&mut runtime);
    let mut samples = Vec::new();
    for _ in 0..8 {
        let started = Instant::now();
        toggle(&mut runtime);
        samples.push(started.elapsed().as_micros());
    }
    median(&mut samples)
}

fn time_preview() -> (u128, usize) {
    use typheme_typst::{CompileReq, InProcessBackend, TypstBackend};
    let source = "Hello $$ x^2 + y^2 $$\n".to_owned();
    let started = Instant::now();
    let event = InProcessBackend::default()
        .compile_preview(CompileReq {
            source,
            generation: 1,
            assets: Vec::new(),
        })
        .expect("display math preview");
    (started.elapsed().as_millis(), event.pages.len())
}

fn median(samples: &mut [u128]) -> u128 {
    samples.sort_unstable();
    samples[samples.len() / 2]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_burst_editor_frames_stay_within_16ms() {
        let mut runtime = runtime();
        let mut samples = Vec::with_capacity(220);
        for _ in 0..220 {
            let started = Instant::now();
            runtime.key(KeyEvent {
                key: Key::Text("x".into()),
                mods: rune::Mods::default(),
            });
            runtime.frame(0.0);
            samples.push(started.elapsed().as_micros());
        }
        let max = samples.iter().copied().max().unwrap_or(0);
        let mut sorted = samples.clone();
        let mid = median(&mut sorted);
        eprintln!(
            "typing_burst n={} max_us={max} median_us={mid}",
            samples.len()
        );
        if cfg!(debug_assertions) {
            return;
        }
        assert!(
            samples.len() >= 200,
            "the burst has to cover at least 200 characters"
        );
        assert!(
            max <= 16_000,
            "editor frame {max} µs exceeds 16 ms; worst samples {:?}",
            samples.iter().rev().take(8).collect::<Vec<_>>()
        );
    }

    #[test]
    fn idle_poll_does_not_request_a_frame() {
        let mut runtime = runtime();
        let mut quiet = 0;
        for _ in 0..120 {
            runtime.frame(16.0);
            let mut changed = true;
            runtime.update(|app, tx| {
                changed = app.poll(0.0, tx);
            });
            if changed {
                quiet = 0;
            } else {
                quiet += 1;
                if quiet == 3 {
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        panic!("poll never went idle; a repaint trigger is still firing with no input");
    }

    #[test]
    fn snappy_profile_prints_samples() {
        let paint_us = time_editor_paint();
        let raster_us = time_page_raster();
        let sample = sample_snappy();
        eprintln!(
            "snappy typing_us={} tab_us={} theme_us={} editor_paint_us={} page_raster_us={} preview_ms={} preview_pages={}",
            sample.typing_us,
            sample.tab_us,
            sample.theme_us,
            paint_us,
            raster_us,
            sample.preview_ms,
            sample.preview_pages
        );
        assert!(sample.preview_pages > 0, "display math must produce a page");
    }
}
