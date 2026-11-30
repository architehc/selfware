use super::*;
use crate::ui::garden::{GardenBed, Season};
use std::collections::HashMap;

fn create_test_garden() -> DigitalGarden {
    let mut garden = DigitalGarden {
        project_name: "test-project".to_string(),
        beds: HashMap::new(),
        total_plants: 0,
        total_lines: 0,
        season: Season::Summer,
        scan_truncated: false,
    };

    let mut bed = GardenBed::new("src");
    bed.add_plant(GardenPlant {
        path: "src/main.rs".to_string(),
        name: "main.rs".to_string(),
        extension: "rs".to_string(),
        lines: 100,
        age_days: 30,
        last_tended_days: 1,
        growth_stage: GrowthStage::Established,
        plant_type: PlantType::Flower,
    });
    bed.add_plant(GardenPlant {
        path: "src/lib.rs".to_string(),
        name: "lib.rs".to_string(),
        extension: "rs".to_string(),
        lines: 250,
        age_days: 45,
        last_tended_days: 0,
        growth_stage: GrowthStage::Mature,
        plant_type: PlantType::Flower,
    });
    garden.total_plants = 2;
    garden.total_lines = 350;
    garden.beds.insert("src".to_string(), bed);

    garden
}

#[test]
fn test_garden_view_new() {
    let view = GardenView::new();
    assert!(view.garden.is_none());
    assert!(view.items.is_empty());
    assert_eq!(view.selected, 0);
}

#[test]
fn test_garden_view_set_garden() {
    let mut view = GardenView::new();
    let garden = create_test_garden();
    view.set_garden(garden);

    assert!(view.garden.is_some());
    assert!(!view.items.is_empty());
    assert_eq!(view.items.len(), 1); // One bed
}

#[test]
fn test_garden_view_expand_collapse() {
    let mut view = GardenView::new();
    let garden = create_test_garden();
    view.set_garden(garden);

    assert_eq!(view.items.len(), 1); // Just the bed

    view.toggle_expand();
    assert_eq!(view.items.len(), 3); // Bed + 2 plants

    view.toggle_expand();
    assert_eq!(view.items.len(), 1); // Back to just bed
}

#[test]
fn test_garden_view_navigation() {
    let mut view = GardenView::new();
    let garden = create_test_garden();
    view.set_garden(garden);
    view.toggle_expand(); // Expand the bed

    assert_eq!(view.selected, 0);

    view.select_next();
    assert_eq!(view.selected, 1);

    view.select_next();
    assert_eq!(view.selected, 2);

    view.select_next();
    assert_eq!(view.selected, 0); // Wrap around

    view.select_prev();
    assert_eq!(view.selected, 2); // Wrap to end
}

#[test]
fn test_garden_view_recent_changes() {
    let mut view = GardenView::new();

    view.mark_changed("src/main.rs");
    assert!(view.has_recent_changes("src/main.rs"));
    assert!(view.has_recent_changes("src")); // Parent path

    view.clear_changes();
    assert!(!view.has_recent_changes("src/main.rs"));
}

#[test]
fn test_garden_item_is_bed() {
    let bed_item = GardenItem::Bed {
        name: "test".to_string(),
        path: "test".to_string(),
        plant_count: 5,
        health: 0.9,
        expanded: false,
    };
    assert!(bed_item.is_bed());

    let plant_item = GardenItem::Plant {
        plant: GardenPlant {
            path: "test.rs".to_string(),
            name: "test.rs".to_string(),
            extension: "rs".to_string(),
            lines: 50,
            age_days: 1,
            last_tended_days: 0,
            growth_stage: GrowthStage::Seedling,
            plant_type: PlantType::Vegetable,
        },
        bed_path: "test".to_string(),
    };
    assert!(!plant_item.is_bed());
}

#[test]
fn test_garden_view_tick() {
    let mut view = GardenView::new();
    let initial_frame = view.animation_frame;

    // Force enough time to pass
    view.last_animation = Instant::now() - std::time::Duration::from_millis(200);
    view.tick();

    assert_ne!(view.animation_frame, initial_frame);
}

#[test]
fn test_garden_view_selected_item() {
    let mut view = GardenView::new();
    assert!(view.selected_item().is_none());

    let garden = create_test_garden();
    view.set_garden(garden);

    let item = view.selected_item();
    assert!(item.is_some());
    assert!(item.unwrap().is_bed());
}

#[test]
fn test_render_health_bar() {
    let view = GardenView::new();

    let bar = view.render_health_bar(1.0, 10);
    assert_eq!(bar.chars().filter(|&c| c == '█').count(), 10);

    let bar = view.render_health_bar(0.5, 10);
    assert_eq!(bar.chars().filter(|&c| c == '█').count(), 5);

    let bar = view.render_health_bar(0.0, 10);
    assert_eq!(bar.chars().filter(|&c| c == '░').count(), 10);
}

#[test]
fn test_garden_item_name_bed() {
    let item = GardenItem::Bed {
        name: "src".to_string(),
        path: "src".to_string(),
        plant_count: 5,
        health: 0.9,
        expanded: false,
    };
    assert_eq!(item.name(), "src");
}

#[test]
fn test_garden_item_name_plant() {
    let item = GardenItem::Plant {
        plant: GardenPlant {
            path: "src/main.rs".to_string(),
            name: "main.rs".to_string(),
            extension: "rs".to_string(),
            lines: 100,
            age_days: 30,
            last_tended_days: 1,
            growth_stage: GrowthStage::Established,
            plant_type: PlantType::Flower,
        },
        bed_path: "src".to_string(),
    };
    assert_eq!(item.name(), "main.rs");
}

#[test]
fn test_set_focused() {
    let mut view = GardenView::new();
    assert!(!view.focused);
    view.set_focused(true);
    assert!(view.focused);
    view.set_focused(false);
    assert!(!view.focused);
}

#[test]
fn test_navigation_on_empty_list() {
    let mut view = GardenView::new();
    // Should not panic
    view.select_next();
    view.select_prev();
    view.toggle_expand();
    assert_eq!(view.selected, 0);
}

#[test]
fn test_select_prev_wrap_around() {
    let mut view = GardenView::new();
    let garden = create_test_garden();
    view.set_garden(garden);
    view.toggle_expand(); // Expand to get 3 items

    assert_eq!(view.selected, 0);
    view.select_prev(); // Should wrap to last item
    assert_eq!(view.selected, view.items.len() - 1);
}

#[test]
fn test_mark_changed_dedup() {
    let mut view = GardenView::new();
    view.mark_changed("src/main.rs");
    view.mark_changed("src/main.rs"); // Duplicate
    view.mark_changed("src/main.rs"); // Duplicate
    assert_eq!(view.recent_changes.len(), 1);
}

#[test]
fn test_mark_changed_max_20() {
    let mut view = GardenView::new();
    for i in 0..25 {
        view.mark_changed(&format!("file_{}.rs", i));
    }
    assert_eq!(view.recent_changes.len(), 20);
    // First 5 should have been removed
    assert!(!view.recent_changes.contains(&"file_0.rs".to_string()));
    assert!(view.recent_changes.contains(&"file_24.rs".to_string()));
}

#[test]
fn test_garden_view_default() {
    let view = GardenView::default();
    assert!(view.garden.is_none());
    assert!(view.items.is_empty());
}

#[test]
fn test_growth_char_all_frames() {
    let mut view = GardenView::new();
    let chars: Vec<&str> = (0..4)
        .map(|i| {
            view.animation_frame = i;
            view.growth_char()
        })
        .collect();
    assert_eq!(chars, vec!["🌱", "🌿", "🍃", "✨"]);
}

#[test]
fn test_garden_view_expand_collapse_selected_and_all() {
    let mut view = GardenView::new();
    let garden = create_test_garden();
    view.set_garden(garden);
    assert_eq!(view.selected_path(), Some("src"));

    view.expand_selected();
    assert_eq!(view.items.len(), 3);

    // Move selection to a child plant (`src/lib.rs`, largest first) and collapse parent bed
    view.select_next();
    assert_eq!(view.selected_path(), Some("src/lib.rs"));
    view.collapse_selected();
    assert_eq!(view.items.len(), 1);
    assert_eq!(view.selected_path(), Some("src"));

    // Expand all and collapse all
    view.toggle_expand_all();
    assert_eq!(view.items.len(), 3);
    view.toggle_expand_all();
    assert_eq!(view.items.len(), 1);

    let report = view.summary_report();
    assert!(report.contains("Digital Garden Status (`test-project`)"));
    assert!(report.contains("2 files (350 lines)"));
}

#[test]
fn test_garden_view_renders_compact_and_full_modes() {
    use ratatui::{backend::TestBackend, Terminal};

    let mut view = GardenView::new();
    view.set_garden(create_test_garden());
    view.expand_selected();
    view.set_focused(true);

    // 1. Compact Dashboard widget mode (44x10)
    let compact_backend = TestBackend::new(44, 10);
    let mut compact_term = Terminal::new(compact_backend).unwrap();
    compact_term
        .draw(|frame| view.render(frame, frame.area()))
        .unwrap();
    let compact_buf = compact_term.backend().buffer();
    let compact_text: String = compact_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(compact_text.contains("Garden View"));
    assert!(compact_text.contains("src"));

    // 2. Full / Zoomed Garden Explorer mode (100x28)
    let full_backend = TestBackend::new(100, 28);
    let mut full_term = Terminal::new(full_backend).unwrap();
    full_term
        .draw(|frame| view.render(frame, frame.area()))
        .unwrap();
    let full_buf = full_term.backend().buffer();
    let full_text: String = full_buf.content().iter().map(|c| c.symbol()).collect();
    assert!(full_text.contains("Garden Controls"));
    assert!(full_text.contains("Details"));
    assert!(full_text.contains("lib.rs"));
}

#[test]
fn test_garden_view_windows_tab_and_enter_file_activation_and_mouse() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::layout::Rect;

    let mut view = GardenView::new();
    view.set_garden(create_test_garden());

    // When Tab focuses GardenView, ensure_any_expanded() expands the first bed automatically
    view.ensure_any_expanded();
    assert_eq!(
        view.items.len(),
        3,
        "first bed should auto-expand so files are immediately visible"
    );

    // Move down to first plant (`src/lib.rs`) using Down arrow
    let action = view.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert_eq!(action, Some(GardenAction::Moved { selected: 1 }));
    assert_eq!(view.selected_path(), Some("src/lib.rs"));

    // Pressing Enter on a file (`Plant`) must return `InspectItem` (not a no-op!)
    let enter_action = view.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        enter_action,
        Some(GardenAction::InspectItem {
            path: "src/lib.rs".to_string(),
            is_bed: false,
        })
    );

    // PageDown, End, Home, PageUp, z (zoom), r (rescan), Esc (return to chat)
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE)),
        Some(GardenAction::Moved { selected: 2 })
    );
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE)),
        Some(GardenAction::Moved { selected: 0 })
    );
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE)),
        Some(GardenAction::ToggleZoom)
    );
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE)),
        Some(GardenAction::Rescan)
    );
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
        Some(GardenAction::ReturnToChat)
    );

    // Clicking inside a compact GardenView pane selects/activates rows
    let area = Rect::new(0, 0, 48, 12);
    // Row 2 is the first tree item (`src` bed: border=1 + header=1 -> y=2)
    let click_bed = view.on_mouse_click(area, 5, 2);
    assert_eq!(
        click_bed,
        Some(GardenAction::ToggledBed {
            path: "src".to_string(),
            expanded: false,
        })
    );
}

#[test]
fn test_garden_view_wide_layout_details_click_returns_none_and_collapsed_focus_click_opens() {
    use ratatui::{backend::TestBackend, layout::Rect, Terminal};

    let mut view = GardenView::new();
    view.set_garden(create_test_garden());

    // 1. Clicking a collapsed selected bed during focus transition (`focused: false -> true`)
    // must OPEN it (`expanded: true`), never double-toggle it closed!
    assert!(!view.focused);
    assert!(matches!(
        view.selected_item(),
        Some(GardenItem::Bed {
            expanded: false,
            ..
        })
    ));
    let wide_area = Rect::new(0, 0, 80, 20);
    view.set_focused(true);
    // In wide layout (80x20, inner 78x18 >= 68x12), tree starts at x=1, y=1 (no 1-row compact header)
    let open_action = view.on_mouse_click(wide_area, 4, 1);
    assert_eq!(
        open_action,
        Some(GardenAction::ToggledBed {
            path: "src".to_string(),
            expanded: true,
        })
    );
    assert_eq!(view.items.len(), 3);

    // Render once at 80x20 so ListState offset is realistic
    let mut term = Terminal::new(TestBackend::new(80, 20)).unwrap();
    term.draw(|f| view.render(f, wide_area)).unwrap();

    // 2. Clicking in the right-hand 42% Details column (`col = 60, row = 2`) MUST return `None`!
    assert_eq!(
        view.on_mouse_click(wide_area, 60, 2),
        None,
        "clicks inside the right-hand Details column must not trigger tree actions"
    );

    // 3. Clicking in the 2-row bottom footer (`row = 17` or `18`) MUST return `None`!
    assert_eq!(view.on_mouse_click(wide_area, 5, 17), None);
    assert_eq!(view.on_mouse_click(wide_area, 5, 18), None);
}

#[test]
fn test_garden_view_page_up_page_down_rescan_selection_and_truncation_banner() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{backend::TestBackend, Terminal};

    let mut garden = DigitalGarden::new("big-garden");
    garden.scan_truncated = true;
    for i in 0..20 {
        garden.add_plant(GardenPlant {
            path: format!("src/mod_{i:02}.rs"),
            name: format!("mod_{i:02}.rs"),
            extension: "rs".to_string(),
            lines: 100 + i,
            age_days: 5,
            last_tended_days: 1,
            growth_stage: GrowthStage::Sprout,
            plant_type: PlantType::Vegetable,
        });
    }

    let mut view = GardenView::new();
    view.set_garden(garden.clone());
    view.expand_selected();
    assert_eq!(view.items.len(), 21); // 1 bed + 20 plants

    // PageDown advances by 8 rows (0 -> 8 -> 16 -> clamped at 20)
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)),
        Some(GardenAction::Moved { selected: 8 })
    );
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)),
        Some(GardenAction::Moved { selected: 16 })
    );
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE)),
        Some(GardenAction::Moved { selected: 20 })
    );

    // PageUp moves back by 8 rows (20 -> 12 -> 4 -> clamped at 0)
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE)),
        Some(GardenAction::Moved { selected: 12 })
    );
    let remembered_path = view.selected_path().unwrap().to_string();
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE)),
        Some(GardenAction::Moved { selected: 4 })
    );
    assert_eq!(
        view.on_key(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE)),
        Some(GardenAction::Moved { selected: 0 })
    );

    // Select `remembered_path`, rescan via `set_garden`, and verify selection + expansion are preserved!
    while view.selected_path() != Some(remembered_path.as_str()) {
        view.select_next();
    }
    view.set_garden(garden);
    assert_eq!(view.selected_path(), Some(remembered_path.as_str()));

    // If the selected item disappears on rescan, `set_garden` falls back cleanly to index 0
    view.set_garden(create_test_garden());
    assert_eq!(view.selected, 0);
    assert_eq!(view.selected_path(), Some("src"));

    // Verify `scan_truncated` surfaces "(capped at 2,500 files)" in summary_report and header
    let mut trunc_garden = create_test_garden();
    trunc_garden.scan_truncated = true;
    view.set_garden(trunc_garden);
    assert!(view.summary_report().contains("(capped at 2,500 files)"));

    let mut term = Terminal::new(TestBackend::new(100, 20)).unwrap();
    term.draw(|f| view.render(f, f.area())).unwrap();
    let rendered: String = term
        .backend()
        .buffer()
        .content()
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(rendered.contains("(capped at 2,500 files)"));
}
