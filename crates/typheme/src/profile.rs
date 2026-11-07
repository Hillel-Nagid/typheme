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
    /// In-process compile of the current buffer, including display math, in milliseconds.
    pub preview_ms: u128,
    pub preview_pages: usize,
}

pub fn sample_snappy() -> SnappySample {
    let typing_us = time_typing();
    let tab_us = time_tab();
    let (preview_ms, preview_pages) = time_preview();
    SnappySample {
        typing_us,
        tab_us,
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
    fn snappy_profile_prints_samples() {
        let sample = sample_snappy();
        eprintln!(
            "snappy typing_us={} tab_us={} preview_ms={} preview_pages={}",
            sample.typing_us, sample.tab_us, sample.preview_ms, sample.preview_pages
        );
        assert!(sample.preview_pages > 0, "display math must produce a page");
    }
}
