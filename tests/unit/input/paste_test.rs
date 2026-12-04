use std::sync::{Arc, Mutex};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use reedline::{
    default_emacs_keybindings, default_vi_insert_keybindings, default_vi_normal_keybindings,
    EditCommand, EditMode, Emacs, FileBackedHistory, Highlighter, History, HistoryItem,
    ReedlineEvent, ReedlineRawEvent, SearchQuery, Vi,
};

use super::*;
use crate::input::{ExpandingHistory, SelfwareHighlighter};

#[test]
fn normalize_paste_payload_normalizes_line_endings_controls_and_trailing_newlines() {
    assert_eq!(normalize_paste_payload("hello\r\n"), "hello");
    assert_eq!(normalize_paste_payload("hello\r\r\n\n"), "hello");
    assert_eq!(normalize_paste_payload("\r\n\n\r"), "");
    assert_eq!(
        normalize_paste_payload("a\r\nb\rc\tindented\0\x07\x1b[31m\n\n"),
        "a\nb\nc\tindented[31m"
    );
    // Trailing horizontal spaces on a copied fragment are preserved; only trailing newlines strip.
    assert_eq!(normalize_paste_payload("let x = 1;  \n"), "let x = 1;  ");
    // Blank internal lines survive while trailing newlines strip.
    assert_eq!(normalize_paste_payload("a\n\nb\n"), "a\n\nb");
}

#[test]
fn normalize_singleline_paste_collapses_crlf_to_single_space() {
    assert_eq!(
        normalize_singleline_paste("line 1\r\nline 2\tindented\0"),
        "line 1 line 2 indented"
    );
    assert_eq!(normalize_singleline_paste("a\rb\nc"), "a b c");
}

#[test]
fn paste_store_thresholds_inline_vs_chip() {
    let mut store = PasteStore::new();

    // 3 lines, <= 300 chars (even with trailing newline before strip) -> Inline
    assert_eq!(
        store.ingest_paste("line 1\r\nline 2\rline 3\n"),
        PasteInsertion::Inline("line 1\nline 2\nline 3".into())
    );
    assert!(store.is_empty());

    // Exact boundary: 300 UTF-8 scalar chars (multi-byte emoji) on 1 line -> Inline
    let exactly_300: String = "🦀".repeat(300);
    assert_eq!(
        store.ingest_paste(&exactly_300),
        PasteInsertion::Inline(exactly_300.clone())
    );
    assert!(store.is_empty());

    // 301 chars on 1 line -> Chip with +0 lines
    let over_300 = format!("{exactly_300}!");
    assert_eq!(
        store.ingest_paste(&over_300),
        PasteInsertion::Chip {
            id: 1,
            token: "[Pasted text #1 +0 lines]".into(),
            extra_lines: 0,
        }
    );

    // 4 lines -> Chip #2 with +3 lines
    assert_eq!(
        store.ingest_paste("l1\nl2\nl3\nl4\n"),
        PasteInsertion::Chip {
            id: 2,
            token: "[Pasted text #2 +3 lines]".into(),
            extra_lines: 3,
        }
    );
    assert_eq!(store.len(), 2);

    // Empty / only-newlines -> Empty without incrementing counter
    assert_eq!(store.ingest_paste("\r\n\n"), PasteInsertion::Empty);
    assert_eq!(store.len(), 2);

    store.clear();
    assert!(store.is_empty());
    assert_eq!(
        store.ingest_paste("1\n2\n3\n4"),
        PasteInsertion::Chip {
            id: 1,
            token: "[Pasted text #1 +3 lines]".into(),
            extra_lines: 3,
        }
    );
}

#[test]
fn paste_store_lossless_multi_chip_and_injection_safe_expansion() {
    let mut store = PasteStore::new();
    let p1 = "fn first() {\n    // contains literal [Pasted text #2 +3 lines]\n    1\n}";
    let p2 = "a\nb\nc\nd";
    let c1 = store.ingest_paste(p1).as_insert_text().unwrap().to_string();
    let c2 = store.ingest_paste(p2).as_insert_text().unwrap().to_string();
    assert_eq!(c1, "[Pasted text #1 +3 lines]");
    assert_eq!(c2, "[Pasted text #2 +3 lines]");

    // User prose around both chips plus an unregistered literal chip token
    let prompt = format!("Compare {c1} with [Pasted text #99 +1 lines] and {c2}!");
    let expanded = store.expand_and_clear(&prompt);
    assert_eq!(
        expanded,
        format!("Compare {p1} with [Pasted text #99 +1 lines] and {p2}!")
    );
    assert!(store.is_empty());
}

#[test]
fn chip_boundary_detection_for_backspace_and_delete() {
    let mut store = PasteStore::new();
    let chip = store
        .ingest_paste("1\n2\n3\n4")
        .as_insert_text()
        .unwrap()
        .to_string();
    let buf = format!("pre {chip} post");
    let start = 4;
    let end = start + chip.len();

    assert_eq!(find_chip_at_backspace(&buf, start, &store), None);
    assert_eq!(
        find_chip_at_backspace(&buf, end, &store),
        Some((start, end))
    );
    assert_eq!(
        find_chip_at_backspace(&buf, start + 3, &store),
        Some((start, end))
    );
    assert_eq!(find_chip_at_backspace(&buf, end + 1, &store), None);

    assert_eq!(find_chip_at_delete(&buf, start, &store), Some((start, end)));
    assert_eq!(
        find_chip_at_delete(&buf, end - 1, &store),
        Some((start, end))
    );
    assert_eq!(find_chip_at_delete(&buf, end, &store), None);
}

#[test]
fn paste_aware_edit_mode_and_highlighter_atomic_chip_deletion_in_emacs_and_vi() {
    for is_vi in [false, true] {
        let store = Arc::new(Mutex::new(PasteStore::new()));
        let snapshot = Arc::new(Mutex::new(None));
        let highlighter = SelfwareHighlighter::new()
            .with_paste_tracking(Arc::clone(&store), Arc::clone(&snapshot));
        let inner: Box<dyn EditMode> = if is_vi {
            Box::new(Vi::new(
                default_vi_insert_keybindings(),
                default_vi_normal_keybindings(),
            ))
        } else {
            Box::new(Emacs::new(default_emacs_keybindings()))
        };
        let mut mode = PasteAwareEditMode::new(inner, Arc::clone(&store), Arc::clone(&snapshot));

        // Seed initial highlighter snapshot
        let _ = highlighter.highlight("hi ", 3);

        // Trailing newline stripped inline paste
        let ev_short =
            mode.parse_event(ReedlineRawEvent::try_from(Event::Paste("world\r\n".into())).unwrap());
        assert_eq!(
            ev_short,
            ReedlineEvent::Edit(vec![EditCommand::InsertString("world".into())])
        );

        // Empty-after-trim paste becomes no-op
        let ev_empty =
            mode.parse_event(ReedlineRawEvent::try_from(Event::Paste("\r\n\n".into())).unwrap());
        assert_eq!(ev_empty, ReedlineEvent::None);

        // 4-line paste becomes chip
        let ev_chip = mode.parse_event(
            ReedlineRawEvent::try_from(Event::Paste("a\r\nb\nc\nd\n".into())).unwrap(),
        );
        assert_eq!(
            ev_chip,
            ReedlineEvent::Edit(vec![EditCommand::InsertString(
                "[Pasted text #1 +3 lines]".into()
            )])
        );

        // Refresh highlighter at end of chip and press Backspace -> atomic MoveToPosition + ReplaceChars
        let full_line = "hi world[Pasted text #1 +3 lines]";
        let styled = highlighter.highlight(full_line, full_line.len());
        assert!(!styled.buffer.is_empty());

        let ev_bs = mode.parse_event(
            ReedlineRawEvent::try_from(Event::Key(KeyEvent::new(
                KeyCode::Backspace,
                KeyModifiers::NONE,
            )))
            .unwrap(),
        );
        assert_eq!(
            ev_bs,
            ReedlineEvent::Edit(vec![
                EditCommand::MoveToPosition {
                    position: 8,
                    select: false
                },
                EditCommand::ReplaceChars("[Pasted text #1 +3 lines]".len(), String::new()),
            ])
        );

        // Re-highlight with cursor at start of chip and press Delete -> atomic deletion
        let _ = highlighter.highlight(full_line, 8);
        let ev_del = mode.parse_event(
            ReedlineRawEvent::try_from(Event::Key(KeyEvent::new(
                KeyCode::Delete,
                KeyModifiers::NONE,
            )))
            .unwrap(),
        );
        assert_eq!(
            ev_del,
            ReedlineEvent::Edit(vec![
                EditCommand::MoveToPosition {
                    position: 8,
                    select: false
                },
                EditCommand::ReplaceChars("[Pasted text #1 +3 lines]".len(), String::new()),
            ])
        );
    }
}

#[test]
fn expanding_history_saves_lossless_expanded_prompt() {
    let store = Arc::new(Mutex::new(PasteStore::new()));
    let chip = store
        .lock()
        .unwrap()
        .ingest_paste("alpha\nbeta\ngamma\ndelta\n")
        .as_insert_text()
        .unwrap()
        .to_string();

    let mut history =
        ExpandingHistory::new(FileBackedHistory::new(100).unwrap(), Arc::clone(&store));
    history
        .save(HistoryItem::from_command_line(format!("run {chip}")))
        .unwrap();

    let items = history
        .search(SearchQuery::everything(
            reedline::SearchDirection::Forward,
            None,
        ))
        .unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].command_line, "run alpha\nbeta\ngamma\ndelta");
    // ExpandingHistory must NOT clear the store before read_line expands it
    assert!(!store.lock().unwrap().is_empty());
}

#[test]
fn slash_menu_only_opens_at_command_start_not_mid_path() {
    let store = Arc::new(Mutex::new(PasteStore::new()));
    let snapshot = Arc::new(Mutex::new(None));
    let highlighter =
        SelfwareHighlighter::new().with_paste_tracking(Arc::clone(&store), Arc::clone(&snapshot));
    let kb = crate::input::SelfwareEditor::build_keybindings(crate::input::InputMode::Emacs);
    let mut mode = PasteAwareEditMode::new(
        Box::new(Emacs::new(kb)),
        Arc::clone(&store),
        Arc::clone(&snapshot),
    );

    // 1. At empty prompt, typing `/` opens `completion_menu`
    let _ = highlighter.highlight("", 0);
    let slash_key = || {
        ReedlineRawEvent::try_from(Event::Key(KeyEvent::new(
            KeyCode::Char('/'),
            KeyModifiers::NONE,
        )))
        .unwrap()
    };
    let ev_col0 = mode.parse_event(slash_key());
    assert_eq!(
        ev_col0,
        ReedlineEvent::Multiple(vec![
            ReedlineEvent::Edit(vec![EditCommand::InsertChar('/')]),
            ReedlineEvent::Menu("completion_menu".to_string()),
        ])
    );

    // 2. Subsequent `/` in `/home/` or mid-line `cat /etc` inserts `/` WITHOUT opening menu
    let _ = highlighter.highlight("/home", 5);
    let ev_second_slash = mode.parse_event(slash_key());
    assert_eq!(
        ev_second_slash,
        ReedlineEvent::Edit(vec![EditCommand::InsertChar('/')])
    );

    let _ = highlighter.highlight("inspect ", 8);
    let ev_midline = mode.parse_event(slash_key());
    assert_eq!(
        ev_midline,
        ReedlineEvent::Edit(vec![EditCommand::InsertChar('/')])
    );
}
