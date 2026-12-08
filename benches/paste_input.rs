//! Criterion benchmarks for M8 (F8): Multiline Bracketed Paste & Newline Handling.
//!
//! Run BEFORE `src/` edits with:
//! `cargo bench --bench paste_input -- --save-baseline before`
//! Run AFTER M8 edits with:
//! `cargo bench --bench paste_input -- --baseline before`

use std::hint::black_box;
use std::time::{Duration, Instant};

use criterion::{
    criterion_group, criterion_main, BatchSize, BenchmarkId, Criterion, SamplingMode, Throughput,
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{backend::TestBackend, Terminal};
use selfware::input::paste::PasteStore;
use selfware::swarm::AgentRole;
use selfware::ui::tui::multichat::{handle_key, render, MultiChatTuiState};
use selfware::ui::tui::{App, AppState};

fn make_mixed_paste_payload(target_bytes: usize) -> String {
    const CHUNK: &str =
        "fn handle_request(req: &str) -> &'static str {\r\n\t// 日本語 🚀 café\r\n\t\"ok\"\r}\n";
    let mut out = String::with_capacity(target_bytes + CHUNK.len());
    while out.len() < target_bytes {
        out.push_str(CHUNK);
    }
    while !out.is_char_boundary(target_bytes.min(out.len())) {
        out.pop();
    }
    if out.len() > target_bytes {
        let mut end = target_bytes;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
    }
    out
}

fn make_multiline_lines(line_count: usize) -> String {
    let mut out = String::with_capacity(line_count * 48);
    for i in 0..line_count {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!("line {i:05}: \tlet val = \"🚀 café 日本語\";"));
    }
    out
}

fn bench_tui_on_paste_chatting(c: &mut Criterion) {
    let mut group = c.benchmark_group("tui_on_paste_chatting");
    for &(label, bytes) in &[
        ("1KB", 1024usize),
        ("16KB", 16 * 1024),
        ("256KB", 256 * 1024),
        ("1MB", 1024 * 1024),
    ] {
        let payload = make_mixed_paste_payload(bytes);
        group.throughput(Throughput::Bytes(payload.len() as u64));
        if bytes >= 256 * 1024 {
            group.sample_size(15);
            group.measurement_time(Duration::from_secs(3));
        }
        group.bench_with_input(BenchmarkId::from_parameter(label), &payload, |b, text| {
            b.iter_batched(
                || App::new("mock-model"),
                |mut app| black_box(app.on_paste_target(black_box(text))),
                BatchSize::SmallInput,
            );
        });
    }
    group.finish();
}

fn bench_tui_on_paste_palette(c: &mut Criterion) {
    let mut group = c.benchmark_group("tui_on_paste_palette");
    group.sampling_mode(SamplingMode::Flat);
    group.sample_size(10);
    group.warm_up_time(Duration::from_millis(500));
    group.measurement_time(Duration::from_secs(2));
    // Note: 256KB is excluded from the BEFORE baseline because unmodified
    // `App::on_paste_target` calls `CommandPalette::on_char` -> `SkimMatcherV2::fuzzy_match`
    // on every character (O(N^2), ~21.7s/iter at 16KB -> >15h for 10 samples at 256KB).
    for &(label, bytes) in &[("1KB", 1024usize), ("4KB", 4 * 1024), ("16KB", 16 * 1024)] {
        let payload = make_mixed_paste_payload(bytes);
        group.throughput(Throughput::Bytes(payload.len() as u64));
        group.bench_with_input(BenchmarkId::from_parameter(label), &payload, |b, text| {
            b.iter_batched(
                || {
                    let mut app = App::new("mock-model");
                    app.state = AppState::Palette;
                    app
                },
                |mut app| black_box(app.on_paste_target(black_box(text))),
                BatchSize::SmallInput,
            );
        });
    }
    group.finish();
}

fn bench_tui_multiline_render_frame(c: &mut Criterion) {
    let mut group = c.benchmark_group("tui_multiline_render_frame");
    for &line_count in &[100usize, 1_000, 10_000] {
        let input = make_multiline_lines(line_count);
        let cursor = input.chars().count();
        if line_count >= 10_000 {
            group.sample_size(20);
        }
        group.bench_with_input(
            BenchmarkId::from_parameter(line_count),
            &(input, cursor),
            |b, (input, cursor)| {
                let mut app = App::new("mock-model");
                app.input = input.clone();
                app.cursor = *cursor;
                let mut terminal = Terminal::new(TestBackend::new(120, 40))
                    .expect("TestBackend terminal should initialize");
                b.iter(|| {
                    terminal
                        .draw(|frame| app.render(frame))
                        .expect("TestBackend draw should succeed");
                    black_box(terminal.backend().buffer().area);
                });
            },
        );
    }
    group.finish();
}

fn bench_tui_multichat_render_and_key(c: &mut Criterion) {
    let mut group = c.benchmark_group("tui_multichat_render_and_key");
    let roles = [AgentRole::Architect, AgentRole::Coder, AgentRole::Tester];
    for &line_count in &[100usize, 1_000] {
        let input = make_multiline_lines(line_count);
        group.bench_with_input(
            BenchmarkId::from_parameter(line_count),
            &input,
            |b, input| {
                let mut state = MultiChatTuiState::new(&roles);
                state.input = input.clone();
                let mut terminal = Terminal::new(TestBackend::new(120, 40))
                    .expect("TestBackend terminal should initialize");
                let now = Instant::now();
                let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
                let bs = KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE);
                b.iter(|| {
                    let _ = black_box(handle_key(&mut state, key));
                    let _ = black_box(handle_key(&mut state, bs));
                    terminal
                        .draw(|frame| render(frame, &state, now))
                        .expect("multichat draw should succeed");
                    black_box(terminal.backend().buffer().area);
                });
            },
        );
    }
    group.finish();
}

fn bench_paste_store_ingest_and_expand(c: &mut Criterion) {
    let mut group = c.benchmark_group("paste_store_ingest_and_expand");
    for &(label, bytes) in &[
        ("1KB", 1024usize),
        ("16KB", 16 * 1024),
        ("256KB", 256 * 1024),
        ("1MB", 1024 * 1024),
    ] {
        let payload = make_mixed_paste_payload(bytes);
        group.throughput(Throughput::Bytes(payload.len() as u64));
        if bytes >= 256 * 1024 {
            group.sample_size(15);
            group.measurement_time(Duration::from_secs(3));
        }
        group.bench_with_input(BenchmarkId::from_parameter(label), &payload, |b, text| {
            b.iter(|| {
                let mut store = PasteStore::new();
                let ins = store.ingest_paste(black_box(text));
                let token = ins.as_insert_text().unwrap_or("");
                let prompt = format!("Analyze:\n{token}");
                black_box(store.expand_and_clear(&prompt))
            });
        });
    }
    group.finish();
}

criterion_group!(
    benches,
    bench_tui_on_paste_chatting,
    bench_tui_on_paste_palette,
    bench_tui_multiline_render_frame,
    bench_tui_multichat_render_and_key,
    bench_paste_store_ingest_and_expand
);
criterion_main!(benches);
