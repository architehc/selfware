//! Interactive Garden View for TUI
//!
//! A zoomable, navigable tree view of the digital garden with:
//! - Hierarchical display of garden beds (directories) and plants (files)
//! - Selection highlighting with file details
//! - Growth animation effects on recently changed files
//! - Health indicators with visual feedback

use super::{tui_border_set, TuiPalette};
use crate::ui::garden::{DigitalGarden, GardenPlant, GrowthStage, PlantType};
use crate::ui::theme::{
    is_ascii_only_enabled, is_reduced_motion_enabled, TerminalAccessibilityProfile,
};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{
        Block, Borders, List, ListItem, ListState, Paragraph, Scrollbar, ScrollbarOrientation,
        ScrollbarState,
    },
    Frame,
};
use std::time::Instant;

/// Navigation state for the garden view
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GardenFocus {
    /// Browsing garden beds (directories)
    Beds,
    /// Browsing plants in a selected bed
    Plants,
}

/// Interactive action returned by `GardenView` when handling keyboard or mouse input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GardenAction {
    /// Moved selection to index (`selected`).
    Moved { selected: usize },
    /// Toggled expansion of a directory bed (`expanded` is the new state).
    ToggledBed { path: String, expanded: bool },
    /// Expanded or collapsed all beds.
    ToggledAll,
    /// Activated a file (`Plant`) or directory (`Bed`) to inspect/analyze in Chat.
    InspectItem { path: String, is_bed: bool },
    /// Copied the selected path (`c` or `y`) to the system clipboard.
    CopySelected { path: String },
    /// Requested a workspace rescan (`r`).
    Rescan,
    /// Requested toggling full-screen zoom on the Garden pane (`z` or `f`).
    ToggleZoom,
    /// Requested returning focus to Chat (`Esc`).
    ReturnToChat,
}

/// A single item in the tree view
#[derive(Debug, Clone)]
pub enum GardenItem {
    /// A garden bed (directory) with plant count
    Bed {
        name: String,
        path: String,
        plant_count: usize,
        health: f32,
        expanded: bool,
    },
    /// A plant (file) within a bed
    Plant {
        plant: GardenPlant,
        bed_path: String,
    },
}

impl GardenItem {
    /// Check if this is a bed
    pub fn is_bed(&self) -> bool {
        matches!(self, GardenItem::Bed { .. })
    }

    /// Get the display name
    pub fn name(&self) -> &str {
        match self {
            GardenItem::Bed { name, .. } => name,
            GardenItem::Plant { plant, .. } => &plant.name,
        }
    }
}

/// Interactive garden view with tree navigation
pub struct GardenView {
    /// The digital garden data
    garden: Option<DigitalGarden>,
    /// Flattened list of visible items for rendering
    items: Vec<GardenItem>,
    /// Currently selected index
    selected: usize,
    /// List state for scrolling
    list_state: ListState,
    /// Whether the view is focused
    focused: bool,
    /// Animation frame for growth effects
    animation_frame: u8,
    /// Last animation update
    last_animation: Instant,
    /// Recently modified paths (for growth animation)
    recent_changes: Vec<String>,
    /// Explicit reduced-motion latch freezing growth animations at static frame 0
    reduced_motion: bool,
}

impl GardenView {
    /// Create a new empty garden view
    pub fn new() -> Self {
        let mut list_state = ListState::default();
        list_state.select(Some(0));

        Self {
            garden: None,
            items: Vec::new(),
            selected: 0,
            list_state,
            focused: false,
            animation_frame: 0,
            last_animation: Instant::now(),
            recent_changes: Vec::new(),
            reduced_motion: is_reduced_motion_enabled(),
        }
    }

    /// Builder setting explicit `reduced_motion` mode on this view.
    pub fn with_reduced_motion(mut self, reduced_motion: bool) -> Self {
        self.set_reduced_motion(reduced_motion);
        self
    }

    /// Enable or disable reduced-motion mode, freezing at deterministic static frame `0` when active.
    pub fn set_reduced_motion(&mut self, reduced_motion: bool) {
        self.reduced_motion = reduced_motion;
        if self.is_reduced_motion() {
            self.animation_frame = 0;
        }
    }

    /// True when reduced motion is active via view override or global UI accessibility latch.
    pub fn is_reduced_motion(&self) -> bool {
        self.reduced_motion || is_reduced_motion_enabled()
    }

    /// Set the garden data, preserving any expanded beds and re-selecting
    /// the previously selected bed or plant path (falling back to `0` if gone).
    pub fn set_garden(&mut self, garden: DigitalGarden) {
        let prev_selected_path = self.selected_path().map(str::to_string);
        let prev_expanded_beds: std::collections::HashSet<String> = self
            .items
            .iter()
            .filter_map(|item| match item {
                GardenItem::Bed {
                    path,
                    expanded: true,
                    ..
                } => Some(path.clone()),
                _ => None,
            })
            .collect();

        self.garden = Some(garden);
        self.rebuild_items();

        if !prev_expanded_beds.is_empty() {
            let mut idx = 0;
            while idx < self.items.len() {
                if let GardenItem::Bed {
                    path,
                    expanded: false,
                    ..
                } = &self.items[idx]
                {
                    if prev_expanded_beds.contains(path) {
                        let path = path.clone();
                        self.expand_bed(idx, &path);
                    }
                }
                idx += 1;
            }
        }

        if self.items.is_empty() {
            self.selected = 0;
            self.list_state.select(None);
        } else if let Some(ref target_path) = prev_selected_path {
            let new_idx = self
                .items
                .iter()
                .position(|item| match item {
                    GardenItem::Bed { path, .. } => path == target_path,
                    GardenItem::Plant { plant, .. } => &plant.path == target_path,
                })
                .unwrap_or(0);
            self.selected = new_idx;
            self.list_state.select(Some(new_idx));
        } else {
            self.selected = 0;
            self.list_state.select(Some(0));
        }
    }

    /// Get reference to garden data
    pub fn garden(&self) -> Option<&DigitalGarden> {
        self.garden.as_ref()
    }

    /// Mark a path as recently changed (for growth animation)
    pub fn mark_changed(&mut self, path: &str) {
        if !self.recent_changes.contains(&path.to_string()) {
            self.recent_changes.push(path.to_string());
            // Keep only last 20 changes
            if self.recent_changes.len() > 20 {
                self.recent_changes.remove(0);
            }
        }
    }

    /// Clear recent changes
    pub fn clear_changes(&mut self) {
        self.recent_changes.clear();
    }

    /// Rebuild the flattened item list from garden data
    fn rebuild_items(&mut self) {
        self.items.clear();

        if let Some(garden) = &self.garden {
            // Sort beds by total lines (largest first)
            let mut beds: Vec<_> = garden.beds.values().collect();
            beds.sort_by_key(|x| std::cmp::Reverse(x.total_lines));

            for bed in beds {
                // Add the bed
                let bed_item = GardenItem::Bed {
                    name: bed.name.clone(),
                    path: bed.path.clone(),
                    plant_count: bed.plants.len(),
                    health: bed.health_score,
                    expanded: false,
                };
                self.items.push(bed_item);
            }
        }
        if self.items.is_empty() {
            self.selected = 0;
            self.list_state.select(None);
        } else {
            self.selected = self.selected.min(self.items.len() - 1);
            self.list_state.select(Some(self.selected));
        }
    }

    /// Ensure at least one bed is expanded so the user immediately sees both
    /// directories and files when focusing the Garden View via `Tab` or mouse.
    pub fn ensure_any_expanded(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let any_expanded = self
            .items
            .iter()
            .any(|item| matches!(item, GardenItem::Bed { expanded: true, .. }));
        if !any_expanded {
            self.expand_selected();
        }
    }

    /// Activate the currently selected item (`Enter` key):
    /// - On a directory (`Bed`): toggles expand/collapse.
    /// - On a file (`Plant`): inspects/opens the file in Chat (`GardenAction::InspectItem`).
    pub fn activate_selected(&mut self) -> Option<GardenAction> {
        if self.items.is_empty() {
            return None;
        }
        let selected = self.selected.min(self.items.len() - 1);
        match &self.items[selected] {
            GardenItem::Bed { path, expanded, .. } => {
                let path = path.clone();
                let was_expanded = *expanded;
                if was_expanded {
                    self.collapse_bed(selected);
                } else {
                    self.expand_bed(selected, &path);
                }
                Some(GardenAction::ToggledBed {
                    path,
                    expanded: !was_expanded,
                })
            }
            GardenItem::Plant { plant, .. } => Some(GardenAction::InspectItem {
                path: plant.path.clone(),
                is_bed: false,
            }),
        }
    }

    /// Move selection up by `step` rows (clamped at 0).
    pub fn page_up(&mut self, step: usize) {
        if self.items.is_empty() {
            return;
        }
        self.selected = self.selected.saturating_sub(step.max(1));
        self.list_state.select(Some(self.selected));
    }

    /// Move selection down by `step` rows (clamped at `items.len() - 1`).
    pub fn page_down(&mut self, step: usize) {
        if self.items.is_empty() {
            return;
        }
        self.selected = (self.selected + step.max(1)).min(self.items.len() - 1);
        self.list_state.select(Some(self.selected));
    }

    /// Jump to first item (`Home`).
    pub fn select_first(&mut self) {
        if !self.items.is_empty() {
            self.selected = 0;
            self.list_state.select(Some(0));
        }
    }

    /// Jump to last item (`End`).
    pub fn select_last(&mut self) {
        if !self.items.is_empty() {
            self.selected = self.items.len() - 1;
            self.list_state.select(Some(self.selected));
        }
    }

    /// Handle a keyboard event while `GardenView` has focus (via `Tab`, `Ctrl+G`, or mouse click).
    /// Returns `Some(GardenAction)` if the key was handled by `GardenView`.
    pub fn on_key(&mut self, key: crossterm::event::KeyEvent) -> Option<GardenAction> {
        use crossterm::event::{KeyCode, KeyEventKind, KeyModifiers};
        if key.kind == KeyEventKind::Release {
            return None;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL)
            || key.modifiers.contains(KeyModifiers::ALT)
        {
            return None;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('K') => {
                self.select_prev();
                Some(GardenAction::Moved {
                    selected: self.selected,
                })
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('J') => {
                self.select_next();
                Some(GardenAction::Moved {
                    selected: self.selected,
                })
            }
            KeyCode::PageUp => {
                self.page_up(8);
                Some(GardenAction::Moved {
                    selected: self.selected,
                })
            }
            KeyCode::PageDown => {
                self.page_down(8);
                Some(GardenAction::Moved {
                    selected: self.selected,
                })
            }
            KeyCode::Home => {
                self.select_first();
                Some(GardenAction::Moved {
                    selected: self.selected,
                })
            }
            KeyCode::End => {
                self.select_last();
                Some(GardenAction::Moved {
                    selected: self.selected,
                })
            }
            KeyCode::Enter => self.activate_selected(),
            KeyCode::Char(' ') => {
                if let Some(GardenItem::Plant { plant, .. }) = self.selected_item() {
                    Some(GardenAction::InspectItem {
                        path: plant.path.clone(),
                        is_bed: false,
                    })
                } else {
                    self.activate_selected()
                }
            }
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char('L') => {
                if self.items.is_empty() {
                    return None;
                }
                let selected = self.selected.min(self.items.len() - 1);
                match &self.items[selected] {
                    GardenItem::Bed {
                        path,
                        expanded: false,
                        ..
                    } => {
                        let path = path.clone();
                        self.expand_bed(selected, &path);
                        Some(GardenAction::ToggledBed {
                            path,
                            expanded: true,
                        })
                    }
                    GardenItem::Bed { expanded: true, .. } => {
                        // Already expanded: step down into first child plant
                        if selected + 1 < self.items.len() {
                            self.selected = selected + 1;
                            self.list_state.select(Some(self.selected));
                        }
                        Some(GardenAction::Moved {
                            selected: self.selected,
                        })
                    }
                    GardenItem::Plant { plant, .. } => Some(GardenAction::InspectItem {
                        path: plant.path.clone(),
                        is_bed: false,
                    }),
                }
            }
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Char('H') => {
                self.collapse_selected();
                Some(GardenAction::Moved {
                    selected: self.selected,
                })
            }
            KeyCode::Char('a') | KeyCode::Char('A') => {
                self.toggle_expand_all();
                Some(GardenAction::ToggledAll)
            }
            KeyCode::Char('r') | KeyCode::Char('R') => Some(GardenAction::Rescan),
            KeyCode::Char('i') | KeyCode::Char('I') | KeyCode::Char('o') | KeyCode::Char('O') => {
                let is_bed = self.selected_item().is_some_and(|item| item.is_bed());
                let path = self.selected_path()?.to_string();
                Some(GardenAction::InspectItem { path, is_bed })
            }
            KeyCode::Char('c') | KeyCode::Char('C') | KeyCode::Char('y') | KeyCode::Char('Y') => {
                let path = self.selected_path()?.to_string();
                Some(GardenAction::CopySelected { path })
            }
            KeyCode::Char('z') | KeyCode::Char('Z') | KeyCode::Char('f') | KeyCode::Char('F') => {
                Some(GardenAction::ToggleZoom)
            }
            KeyCode::Esc => Some(GardenAction::ReturnToChat),
            _ => None,
        }
    }

    /// Compute the exact `Rect` where `render` draws the interactive tree list.
    /// In full mode (`inner.width >= 68 && inner.height >= 12`), only the left
    /// 58% (`chunks[0]`) holds the tree; the right 42% Details column and bottom
    /// 2-row footer are excluded.
    fn tree_layout_area(area: Rect) -> Option<Rect> {
        if area.width < 4 || area.height < 3 {
            return None;
        }
        let inner = Block::default().borders(Borders::ALL).inner(area);
        if inner.width == 0 || inner.height == 0 {
            return None;
        }
        if inner.width < 68 || inner.height < 12 {
            let has_footer = inner.height >= 6;
            let constraints = if has_footer {
                vec![
                    Constraint::Length(1),
                    Constraint::Min(2),
                    Constraint::Length(2),
                ]
            } else {
                vec![Constraint::Length(1), Constraint::Min(1)]
            };
            let vchunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints(constraints)
                .split(inner);
            Some(vchunks[1])
        } else {
            let vchunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Min(6), Constraint::Length(2)])
                .split(inner);
            let chunks = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
                .split(vchunks[0]);
            Some(chunks[0])
        }
    }

    /// Handle a mouse left-click inside `area` (`(col, row)` in terminal coords).
    /// Selects the clicked tree row and toggles/activates it if clicked directly.
    pub fn on_mouse_click(&mut self, area: Rect, col: u16, row: u16) -> Option<GardenAction> {
        if self.items.is_empty() {
            return None;
        }
        let tree_area = Self::tree_layout_area(area)?;
        if col < tree_area.x
            || col >= tree_area.x.saturating_add(tree_area.width)
            || row < tree_area.y
            || row >= tree_area.y.saturating_add(tree_area.height)
        {
            return None;
        }
        let clicked_offset = (row - tree_area.y) as usize + self.list_state.offset();
        if clicked_offset < self.items.len() {
            let already_selected = self.selected == clicked_offset;
            self.selected = clicked_offset;
            self.list_state.select(Some(clicked_offset));
            if already_selected || self.items[clicked_offset].is_bed() {
                return self.activate_selected();
            }
            return Some(GardenAction::Moved {
                selected: self.selected,
            });
        }
        None
    }

    /// Toggle expansion of the selected bed
    pub fn toggle_expand(&mut self) {
        if self.items.is_empty() {
            return;
        }

        let selected = self.selected.min(self.items.len() - 1);

        match &self.items[selected] {
            GardenItem::Bed { path, expanded, .. } => {
                let path = path.clone();
                let was_expanded = *expanded;

                if was_expanded {
                    // Collapse: remove plants after this bed
                    self.collapse_bed(selected);
                } else {
                    // Expand: insert plants after this bed
                    self.expand_bed(selected, &path);
                }
            }
            GardenItem::Plant { .. } => {
                // Select the plant for details
            }
        }
    }

    /// Expand a bed at the given index
    fn expand_bed(&mut self, index: usize, bed_path: &str) {
        if let Some(GardenItem::Bed { expanded, .. }) = self.items.get_mut(index) {
            *expanded = true;
        }

        if let Some(garden) = &self.garden {
            if let Some(bed) = garden.beds.get(bed_path) {
                // Sort plants by lines
                let mut plants: Vec<_> = bed.plants.iter().collect();
                plants.sort_by_key(|x| std::cmp::Reverse(x.lines));

                // Insert plants after the bed
                let plant_items: Vec<GardenItem> = plants
                    .into_iter()
                    .map(|p| GardenItem::Plant {
                        plant: p.clone(),
                        bed_path: bed_path.to_string(),
                    })
                    .collect();

                for (i, item) in plant_items.into_iter().enumerate() {
                    self.items.insert(index + 1 + i, item);
                }
            }
        }
    }

    /// Collapse a bed at the given index
    fn collapse_bed(&mut self, index: usize) {
        if let Some(GardenItem::Bed { expanded, .. }) = self.items.get_mut(index) {
            *expanded = false;
        }

        // Remove all plants following this bed until we hit another bed or end
        let mut remove_count = 0;
        for item in self.items.iter().skip(index + 1) {
            if item.is_bed() {
                break;
            }
            remove_count += 1;
        }

        for _ in 0..remove_count {
            self.items.remove(index + 1);
        }

        // Adjust selection if needed
        if self.selected > index && self.selected <= index + remove_count {
            self.selected = index;
            self.list_state.select(Some(index));
        } else if self.selected > index + remove_count {
            self.selected -= remove_count;
            self.list_state.select(Some(self.selected));
        }
    }

    /// Move selection up
    pub fn select_prev(&mut self) {
        if self.items.is_empty() {
            return;
        }

        if self.selected > 0 {
            self.selected -= 1;
        } else {
            self.selected = self.items.len() - 1;
        }
        self.list_state.select(Some(self.selected));
    }

    /// Move selection down
    pub fn select_next(&mut self) {
        if self.items.is_empty() {
            return;
        }

        if self.selected < self.items.len() - 1 {
            self.selected += 1;
        } else {
            self.selected = 0;
        }
        self.list_state.select(Some(self.selected));
    }

    /// Get the currently selected item
    pub fn selected_item(&self) -> Option<&GardenItem> {
        self.items.get(self.selected)
    }

    /// Return the relative path of the currently selected bed or plant.
    pub fn selected_path(&self) -> Option<&str> {
        match self.selected_item()? {
            GardenItem::Bed { path, .. } => Some(path.as_str()),
            GardenItem::Plant { plant, .. } => Some(plant.path.as_str()),
        }
    }

    /// Expand the currently selected item if it is a collapsed bed.
    pub fn expand_selected(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let selected = self.selected.min(self.items.len() - 1);
        if let GardenItem::Bed {
            path,
            expanded: false,
            ..
        } = &self.items[selected]
        {
            let path = path.clone();
            self.expand_bed(selected, &path);
        }
    }

    /// Collapse the currently selected bed, or jump to and collapse the parent
    /// bed if a plant is currently selected.
    pub fn collapse_selected(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let selected = self.selected.min(self.items.len() - 1);
        match &self.items[selected] {
            GardenItem::Bed { expanded: true, .. } => {
                self.collapse_bed(selected);
            }
            GardenItem::Plant { .. } => {
                // Find the parent bed above `selected`
                for idx in (0..selected).rev() {
                    if self.items[idx].is_bed() {
                        self.selected = idx;
                        self.list_state.select(Some(idx));
                        self.collapse_bed(idx);
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    /// Toggle all beds between expanded and collapsed.
    pub fn toggle_expand_all(&mut self) {
        if self.items.is_empty() {
            return;
        }
        let any_collapsed = self.items.iter().any(|item| {
            matches!(
                item,
                GardenItem::Bed {
                    expanded: false,
                    ..
                }
            )
        });
        if any_collapsed {
            let mut idx = 0;
            while idx < self.items.len() {
                if let GardenItem::Bed {
                    path,
                    expanded: false,
                    ..
                } = &self.items[idx]
                {
                    let path = path.clone();
                    self.expand_bed(idx, &path);
                }
                idx += 1;
            }
        } else {
            self.rebuild_items();
            self.selected = 0;
            self.list_state.select(Some(0));
        }
    }

    /// Generate a formatted text report of all garden beds and codebase health
    /// for `/garden status` in TUI Chat.
    pub fn summary_report(&self) -> String {
        let Some(garden) = &self.garden else {
            return "🌱 Garden View: no workspace scan available yet. Run `/garden rescan`."
                .to_string();
        };
        let mut beds: Vec<_> = garden.beds.values().collect();
        beds.sort_by_key(|b| std::cmp::Reverse(b.total_lines));

        let overall_pct = garden
            .tended_fraction()
            .map(|h| format!("{:.0}%", h * 100.0))
            .unwrap_or_else(|| "n/a".to_string());
        let cap_note = if garden.scan_truncated {
            " (capped at 2,500 files)"
        } else {
            ""
        };

        let mut out = format!(
            "🌳 Digital Garden Status (`{}`):\n  \
             • Season: {} {}\n  \
             • Total:  {} files{} ({} lines) across {} beds · {} active (changed ≤90d)\n  \
             • Top Garden Beds (Directories):\n",
            garden.project_name,
            garden.season.glyph(),
            garden.season.description(),
            garden.total_plants,
            cap_note,
            garden.total_lines,
            beds.len(),
            overall_pct,
        );

        for bed in beds.iter().take(10) {
            let icon = if bed.health_score > 0.8 {
                "🌸"
            } else if bed.health_score > 0.5 {
                "🌿"
            } else {
                "🥀"
            };
            out.push_str(&format!(
                "    {} {:<22} {:>4} files · {:>7} lines · {:>3.0}% active\n",
                icon,
                bed.path,
                bed.plants.len(),
                bed.total_lines,
                bed.health_score * 100.0
            ));
        }
        out.push_str(
            "  • Tip: Press `Ctrl+G` (or run `/garden`) to open the interactive Garden Explorer (`↑/↓/j/k` move, `Enter` expand, `a` expand all, `i` inspect in chat).",
        );
        out
    }

    /// Set focused state
    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    /// Update animation state (frozen at static frame `0` when reduced motion is active).
    pub fn tick(&mut self) {
        if self.is_reduced_motion() {
            self.animation_frame = 0;
            return;
        }
        if self.last_animation.elapsed().as_millis() > 150 {
            self.animation_frame = (self.animation_frame + 1) % 4;
            self.last_animation = Instant::now();
        }
    }

    /// Get growth animation character (frozen at deterministic frame `0` under reduced motion).
    #[cfg(test)]
    fn growth_char(&self) -> &'static str {
        self.growth_char_for(is_ascii_only_enabled(), self.is_reduced_motion())
    }

    fn growth_char_for(&self, ascii_only: bool, reduced_motion: bool) -> &'static str {
        let frame = if reduced_motion {
            0
        } else {
            self.animation_frame % 4
        };
        if ascii_only {
            match frame {
                0 => "*",
                1 => "+",
                2 => "o",
                _ => ".",
            }
        } else {
            match frame {
                0 => "🌱",
                1 => "🌿",
                2 => "🍃",
                _ => "✨",
            }
        }
    }

    /// Check if a path has recent changes
    fn has_recent_changes(&self, path: &str) -> bool {
        self.recent_changes
            .iter()
            .any(|p| p.contains(path) || path.contains(p))
    }

    /// Render the garden view (adapts automatically between compact dashboard
    /// widget and full-screen / zoomed interactive explorer).
    pub fn render(&mut self, frame: &mut Frame, area: Rect) {
        let mut profile = TerminalAccessibilityProfile::detect();
        profile.reduced_motion = self.is_reduced_motion();
        self.render_with_profile(frame, area, &profile);
    }

    /// Render the garden view honoring an explicit [`TerminalAccessibilityProfile`]
    /// (pure 7-bit ASCII chrome borders/icons under `ascii_only` while preserving all
    /// UTF-8 directory and file names byte-for-byte, and static frame invariance under
    /// `reduced_motion`).
    pub fn render_with_profile(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        profile: &TerminalAccessibilityProfile,
    ) {
        if area.width < 10 || area.height < 3 {
            return;
        }
        let ascii = profile.ascii_only || is_ascii_only_enabled();
        let reduced = profile.reduced_motion || self.is_reduced_motion();
        if reduced {
            self.animation_frame = 0;
        }
        frame.render_widget(ratatui::widgets::Clear, area);

        let border_style = if self.focused {
            TuiPalette::title_style()
        } else {
            TuiPalette::border_style()
        };

        // Get season and stats from garden
        let (season_glyph, season_desc, total_plants, total_lines, tended_pct, scan_truncated) =
            self.garden
                .as_ref()
                .map(|g| {
                    let pct = g
                        .tended_fraction()
                        .map(|h| (h * 100.0).round() as u8)
                        .unwrap_or(0);
                    let glyph = if ascii {
                        match g.season {
                            crate::ui::garden::Season::Spring => "[spr]",
                            crate::ui::garden::Season::Summer => "[sum]",
                            crate::ui::garden::Season::Autumn => "[aut]",
                            crate::ui::garden::Season::Winter => "[win]",
                        }
                    } else {
                        g.season.glyph()
                    };
                    (
                        glyph,
                        g.season.description(),
                        g.total_plants,
                        g.total_lines,
                        pct,
                        g.scan_truncated,
                    )
                })
                .unwrap_or((if ascii { "[g]" } else { "🌱" }, "unknown", 0, 0, 0, false));

        let cap_suffix = if scan_truncated {
            " (capped at 2,500 files)"
        } else {
            ""
        };

        let title = select_garden_block_title_for(
            area.width,
            self.focused,
            season_glyph,
            total_plants,
            scan_truncated,
            ascii,
        );

        let block = Block::default()
            .borders(Borders::ALL)
            .border_set(tui_border_set(profile))
            .border_style(border_style)
            .title(Span::styled(title, TuiPalette::title_style()));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        if inner.width == 0 || inner.height == 0 {
            return;
        }

        if self.items.is_empty() {
            let empty_copy = if ascii {
                "  [*] No garden data scanned yet.\n  Press [r] or run `/garden rescan` in chat."
            } else {
                "  🌱 No garden data scanned yet.\n  Press [r] or run `/garden rescan` in chat."
            };
            let empty = Paragraph::new(empty_copy).style(TuiPalette::muted_style());
            frame.render_widget(empty, inner);
            return;
        }

        // Compact mode when embedded in the right-hand Dashboard column (`width < 68` or `height < 12`):
        // avoid a 70/30 horizontal split that crushes the Details panel into ~10 columns.
        if inner.width < 68 || inner.height < 12 {
            let has_footer = inner.height >= 6;
            let constraints = if has_footer {
                vec![
                    Constraint::Length(1),
                    Constraint::Min(2),
                    Constraint::Length(2),
                ]
            } else {
                vec![Constraint::Length(1), Constraint::Min(1)]
            };
            let vchunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints(constraints)
                .split(inner);

            let stats_tail = if ascii {
                format!(" * {} lines * {}% <=90d", total_lines, tended_pct)
            } else {
                format!(" · {} lines · {}% ≤90d", total_lines, tended_pct)
            };
            let header_line = Line::from(vec![
                Span::styled(
                    format!(" {} {} files{}", season_glyph, total_plants, cap_suffix),
                    Style::default()
                        .fg(TuiPalette::AMBER)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(stats_tail, TuiPalette::muted_style()),
            ]);
            frame.render_widget(Paragraph::new(header_line), vchunks[0]);

            self.render_tree_for(frame, vchunks[1], ascii, reduced);

            if has_footer {
                let selected_summary = match self.selected_item() {
                    Some(GardenItem::Bed {
                        path,
                        plant_count,
                        health,
                        expanded,
                        ..
                    }) => format!(
                        " {} {} ({}f, {:.0}%) [{}]",
                        if ascii { "[D]" } else { "📁" },
                        path,
                        plant_count,
                        health * 100.0,
                        if *expanded {
                            "Enter: collapse"
                        } else {
                            "Enter: expand"
                        }
                    ),
                    Some(GardenItem::Plant { plant, .. }) => format!(
                        " {} {} ({}L, {}) [Enter/i: inspect]",
                        if ascii { "[F]" } else { "📄" },
                        plant.path,
                        plant.lines,
                        plant.growth_stage.description()
                    ),
                    None => " Select a bed or file".to_string(),
                };
                let key_hint = if ascii {
                    if inner.width >= 54 {
                        " ^v/jk move * Enter open/expand * a all * z zoom * i chat"
                    } else {
                        " ^v/jk move * Enter open * a all * z zoom"
                    }
                } else if inner.width >= 54 {
                    " ↑↓/jk move · Enter open/expand · a all · z zoom · i chat"
                } else {
                    " ↑↓/jk move · Enter open · a all · z zoom"
                };
                let footer_lines = vec![
                    Line::from(Span::styled(
                        selected_summary,
                        Style::default().fg(TuiPalette::BLOOM),
                    )),
                    Line::from(Span::styled(key_hint, TuiPalette::muted_style())),
                ];
                frame.render_widget(Paragraph::new(footer_lines), vchunks[2]);
            }
            return;
        }

        // Full / Zoomed mode (`inner.width >= 68 && inner.height >= 12`):
        // Split vertically into main body (Tree 58% | Details 42%) + 2-row interactive key bar.
        let vchunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(6), Constraint::Length(2)])
            .split(inner);

        let chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
            .split(vchunks[0]);

        // Render tree view
        self.render_tree_for(frame, chunks[0], ascii, reduced);

        // Render details panel
        self.render_details_for(
            frame,
            chunks[1],
            season_desc,
            total_plants,
            total_lines,
            profile,
            ascii,
        );

        // Render interactive key legend at the bottom
        let controls_label = if ascii {
            " [G] Garden Controls: "
        } else {
            " 🧭 Garden Controls: "
        };
        let nav_keys = if ascii { "[^/v/j/k]" } else { "[↑/↓/j/k]" };
        let ws_summary = if ascii {
            format!(
                " [stats] Workspace: {} files{} * {} total lines * {}% changed in last 90 days * Season: {} {}",
                total_plants, cap_suffix, total_lines, tended_pct, season_glyph, season_desc
            )
        } else {
            format!(
                " 📊 Workspace: {} files{} · {} total lines · {}% changed in last 90 days · Season: {} {}",
                total_plants, cap_suffix, total_lines, tended_pct, season_glyph, season_desc
            )
        };
        let footer = Paragraph::new(vec![
            Line::from(vec![
                Span::styled(
                    controls_label,
                    Style::default()
                        .fg(TuiPalette::AMBER)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(nav_keys, Style::default().fg(TuiPalette::BLOOM)),
                Span::raw(" Navigate  "),
                Span::styled("[Enter]", Style::default().fg(TuiPalette::BLOOM)),
                Span::raw(" Expand Bed / Inspect File  "),
                Span::styled("[a]", Style::default().fg(TuiPalette::BLOOM)),
                Span::raw(" All  "),
                Span::styled("[r]", Style::default().fg(TuiPalette::BLOOM)),
                Span::raw(" Rescan  "),
                Span::styled("[i]", Style::default().fg(TuiPalette::BLOOM)),
                Span::raw(" Inspect  "),
                Span::styled("[z / Ctrl+G / Esc]", Style::default().fg(TuiPalette::AMBER)),
                Span::raw(" Chat"),
            ]),
            Line::from(Span::styled(ws_summary, TuiPalette::muted_style())),
        ]);
        frame.render_widget(footer, vchunks[1]);
    }

    /// Render the tree view
    fn render_tree_for(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        ascii: bool,
        reduced_motion: bool,
    ) {
        let items: Vec<ListItem> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let is_selected = i == self.selected;

                match item {
                    GardenItem::Bed {
                        name,
                        plant_count,
                        health,
                        expanded,
                        path,
                    } => {
                        let expand_icon = if ascii {
                            if *expanded {
                                "v"
                            } else {
                                ">"
                            }
                        } else if *expanded {
                            "▼"
                        } else {
                            "▶"
                        };
                        let health_icon = if ascii {
                            if *health > 0.8 {
                                "[*]"
                            } else if *health > 0.5 {
                                "[~]"
                            } else {
                                "[!]"
                            }
                        } else if *health > 0.8 {
                            "🌸"
                        } else if *health > 0.5 {
                            "🌿"
                        } else {
                            "🥀"
                        };

                        let growth_anim = if self.has_recent_changes(path) {
                            format!(" {}", self.growth_char_for(ascii, reduced_motion))
                        } else {
                            String::new()
                        };

                        let style = if is_selected {
                            TuiPalette::selected_style()
                        } else {
                            Style::default().fg(TuiPalette::AMBER)
                        };
                        let meta_str = if ascii {
                            format!(
                                " ({} files * {:.0}% <=90d){}",
                                plant_count,
                                health * 100.0,
                                growth_anim
                            )
                        } else {
                            format!(
                                " ({} files · {:.0}% ≤90d){}",
                                plant_count,
                                health * 100.0,
                                growth_anim
                            )
                        };

                        ListItem::new(Line::from(vec![
                            Span::styled(format!("{} ", expand_icon), TuiPalette::muted_style()),
                            Span::styled(format!("{} ", health_icon), style),
                            Span::styled(name, style.add_modifier(Modifier::BOLD)),
                            Span::styled(meta_str, TuiPalette::muted_style()),
                        ]))
                    }
                    GardenItem::Plant { plant, bed_path } => {
                        let indent = "    ";
                        let type_icon = if ascii {
                            match plant.plant_type {
                                PlantType::Flower => "[*]",
                                PlantType::Herb => "[^]",
                                PlantType::Vegetable => "[v]",
                                PlantType::Fruit => "[o]",
                                PlantType::Pollinator => "[+]",
                                PlantType::Roots => "[r]",
                                PlantType::Trellis => "[#]",
                            }
                        } else {
                            match plant.plant_type {
                                PlantType::Flower => "🌺",
                                PlantType::Herb => "🌿",
                                PlantType::Vegetable => "🥬",
                                PlantType::Fruit => "🍎",
                                PlantType::Pollinator => "🐝",
                                PlantType::Roots => "🥕",
                                PlantType::Trellis => "🧱",
                            }
                        };

                        let stage_color = match plant.growth_stage {
                            GrowthStage::Seedling => TuiPalette::SAGE,
                            GrowthStage::Sprout => TuiPalette::GARDEN_GREEN,
                            GrowthStage::Established => TuiPalette::BLOOM,
                            GrowthStage::Mature => TuiPalette::AMBER,
                            GrowthStage::Ancient => TuiPalette::COPPER,
                            GrowthStage::Wilting => TuiPalette::FROST,
                        };

                        let growth_anim = if self.has_recent_changes(&plant.path)
                            || self.has_recent_changes(bed_path)
                        {
                            format!(" {}", self.growth_char_for(ascii, reduced_motion))
                        } else {
                            String::new()
                        };

                        let style = if is_selected {
                            TuiPalette::selected_style()
                        } else {
                            Style::default().fg(stage_color)
                        };

                        ListItem::new(Line::from(vec![
                            Span::raw(indent),
                            Span::styled(format!("{} ", type_icon), style),
                            Span::styled(&plant.name, style),
                            Span::styled(
                                format!(" {} lines{}", plant.lines, growth_anim),
                                TuiPalette::muted_style(),
                            ),
                        ]))
                    }
                }
            })
            .collect();

        let list = List::new(items).highlight_style(TuiPalette::selected_style());

        frame.render_stateful_widget(list, area, &mut self.list_state);

        // Render scrollbar if needed
        if self.items.len() > area.height as usize {
            let scrollbar = if ascii {
                Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .begin_symbol(Some("^"))
                    .end_symbol(Some("v"))
                    .thumb_symbol("#")
                    .track_symbol(Some("|"))
            } else {
                Scrollbar::new(ScrollbarOrientation::VerticalRight)
            };
            let mut scrollbar_state = ScrollbarState::new(self.items.len()).position(self.selected);
            frame.render_stateful_widget(scrollbar, area, &mut scrollbar_state);
        }
    }

    /// Render the details panel
    #[allow(clippy::too_many_arguments)]
    fn render_details_for(
        &self,
        frame: &mut Frame,
        area: Rect,
        season: &str,
        total_plants: usize,
        total_lines: usize,
        profile: &TerminalAccessibilityProfile,
        ascii: bool,
    ) {
        let block = Block::default()
            .borders(Borders::LEFT)
            .border_set(tui_border_set(profile))
            .border_style(TuiPalette::border_style())
            .title(Span::styled(" Details ", TuiPalette::muted_style()));

        let inner = block.inner(area);
        frame.render_widget(block, area);

        let sep = if ascii { " * " } else { " · " };
        let details = match self.selected_item() {
            Some(GardenItem::Bed {
                name,
                path,
                plant_count,
                health,
                ..
            }) => {
                let health_bar = self.render_health_bar_for(*health, 15, ascii);
                let health_pct = format!("{:.0}%", health * 100.0);

                vec![
                    Line::from(vec![
                        Span::styled(
                            if ascii { "[D] Bed: " } else { "📁 Bed: " },
                            TuiPalette::muted_style(),
                        ),
                        Span::styled(name, TuiPalette::title_style()),
                    ]),
                    Line::from(""),
                    Line::from(vec![Span::styled("Path: ", TuiPalette::muted_style())]),
                    Line::from(Span::styled(path, TuiPalette::path_style())),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("Plants: ", TuiPalette::muted_style()),
                        Span::styled(
                            plant_count.to_string(),
                            Style::default().fg(TuiPalette::AMBER),
                        ),
                    ]),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled(
                            if ascii {
                                "Changed <=90 days: "
                            } else {
                                "Changed ≤90 days: "
                            },
                            TuiPalette::muted_style(),
                        ),
                        Span::styled(
                            health_pct,
                            if *health > 0.7 {
                                TuiPalette::success_style()
                            } else if *health > 0.4 {
                                TuiPalette::warning_style()
                            } else {
                                TuiPalette::error_style()
                            },
                        ),
                    ]),
                    Line::from(Span::raw(health_bar)),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled(
                            "Enter",
                            Style::default()
                                .fg(TuiPalette::SAGE)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(format!(" expand/collapse{sep}"), TuiPalette::muted_style()),
                        Span::styled(
                            "a",
                            Style::default()
                                .fg(TuiPalette::SAGE)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(format!(" all{sep}"), TuiPalette::muted_style()),
                        Span::styled(
                            "i",
                            Style::default()
                                .fg(TuiPalette::SAGE)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(" inspect", TuiPalette::muted_style()),
                    ]),
                ]
            }
            Some(GardenItem::Plant { plant, .. }) => {
                let stage_desc = plant.growth_stage.description();
                let type_desc = plant.plant_type.description();
                let age_str = if plant.age_days == 1 {
                    "1 day".to_string()
                } else {
                    format!("{} days", plant.age_days)
                };
                let tended_str = if plant.last_tended_days == 0 {
                    "today".to_string()
                } else if plant.last_tended_days == 1 {
                    "yesterday".to_string()
                } else {
                    format!("{} days ago", plant.last_tended_days)
                };
                let stage_label = if ascii {
                    stage_desc.to_string()
                } else {
                    format!("{} {}", plant.growth_stage.glyph(), stage_desc)
                };

                vec![
                    Line::from(vec![
                        Span::styled(
                            if ascii { "[F] Plant: " } else { "📄 Plant: " },
                            TuiPalette::muted_style(),
                        ),
                        Span::styled(&plant.name, TuiPalette::title_style()),
                    ]),
                    Line::from(Span::styled(&plant.path, TuiPalette::path_style())),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("Type: ", TuiPalette::muted_style()),
                        Span::styled(type_desc, Style::default().fg(TuiPalette::COPPER)),
                    ]),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("Stage: ", TuiPalette::muted_style()),
                        Span::styled(
                            stage_label,
                            match plant.growth_stage {
                                GrowthStage::Wilting => TuiPalette::warning_style(),
                                GrowthStage::Ancient => Style::default().fg(TuiPalette::COPPER),
                                _ => TuiPalette::success_style(),
                            },
                        ),
                    ]),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("Lines: ", TuiPalette::muted_style()),
                        Span::styled(
                            plant.lines.to_string(),
                            Style::default().fg(TuiPalette::AMBER),
                        ),
                    ]),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("Age: ", TuiPalette::muted_style()),
                        Span::styled(age_str, TuiPalette::muted_style()),
                    ]),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("Last tended: ", TuiPalette::muted_style()),
                        Span::styled(
                            tended_str,
                            if plant.last_tended_days > 30 {
                                TuiPalette::warning_style()
                            } else {
                                TuiPalette::muted_style()
                            },
                        ),
                    ]),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled(
                            "Press [Enter] or [i]",
                            Style::default()
                                .fg(TuiPalette::SAGE)
                                .add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(" to inspect & analyze in Chat", TuiPalette::muted_style()),
                    ]),
                ]
            }
            None => {
                // Show garden summary
                vec![
                    Line::from(Span::styled(
                        if ascii {
                            "[G] Garden Summary"
                        } else {
                            "🌳 Garden Summary"
                        },
                        TuiPalette::title_style(),
                    )),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("Season: ", TuiPalette::muted_style()),
                        Span::styled(season, Style::default().fg(TuiPalette::AMBER)),
                    ]),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("Total plants: ", TuiPalette::muted_style()),
                        Span::styled(
                            total_plants.to_string(),
                            Style::default().fg(TuiPalette::GARDEN_GREEN),
                        ),
                    ]),
                    Line::from(""),
                    Line::from(vec![
                        Span::styled("Total lines: ", TuiPalette::muted_style()),
                        Span::styled(
                            total_lines.to_string(),
                            Style::default().fg(TuiPalette::BLOOM),
                        ),
                    ]),
                    Line::from(""),
                    Line::from(Span::styled(
                        if ascii {
                            "Navigate with ^v"
                        } else {
                            "Navigate with ↑↓"
                        },
                        TuiPalette::muted_style(),
                    )),
                    Line::from(Span::styled("Enter to expand", TuiPalette::muted_style())),
                ]
            }
        };

        let paragraph = Paragraph::new(details).wrap(ratatui::widgets::Wrap { trim: false });
        frame.render_widget(paragraph, inner);
    }

    /// Render a health bar
    #[cfg(test)]
    fn render_health_bar(&self, health: f32, width: usize) -> String {
        self.render_health_bar_for(health, width, is_ascii_only_enabled())
    }

    fn render_health_bar_for(&self, health: f32, width: usize, ascii: bool) -> String {
        let filled = ((health * width as f32) as usize).min(width);
        let empty = width - filled;
        if ascii {
            format!("{}{}", "#".repeat(filled), ".".repeat(empty))
        } else {
            format!("{}{}", "█".repeat(filled), "░".repeat(empty))
        }
    }
}

impl Default for GardenView {
    fn default() -> Self {
        Self::new()
    }
}

/// Truncate `s` to at most `max_cols` Unicode display columns without splitting
/// multi-byte codepoints or grapheme clusters.
fn truncate_to_display_width(s: &str, max_cols: usize) -> String {
    crate::ui::components::truncate_to_display_width(s, max_cols)
}

/// Choose a Garden View block title whose actual Unicode display width fits inside
/// `area_width.saturating_sub(2)` (accounting for left and right block borders),
/// preserving focus hints and the `(capped)` / `(cap)` indicator across narrow panes.
#[allow(dead_code)]
pub(crate) fn select_garden_block_title(
    area_width: u16,
    focused: bool,
    season_glyph: &str,
    total_plants: usize,
    scan_truncated: bool,
) -> String {
    select_garden_block_title_for(
        area_width,
        focused,
        season_glyph,
        total_plants,
        scan_truncated,
        false,
    )
}

/// Profile-aware Garden View block title selector that measures candidate display width
/// *after* ASCII chrome substitution when `ascii` is active, preventing post-selection
/// expansion from overflowing 80-column borders and clipping closing key hints.
pub(crate) fn select_garden_block_title_for(
    area_width: u16,
    focused: bool,
    season_glyph: &str,
    total_plants: usize,
    scan_truncated: bool,
    ascii: bool,
) -> String {
    use unicode_width::UnicodeWidthStr;

    let max_cols = area_width.saturating_sub(2) as usize;
    if max_cols == 0 {
        return String::new();
    }
    let icon = if ascii { "[G]" } else { "🌳" };
    let season_glyph = crate::ui::components::tui_safe_text(season_glyph);

    let candidates: Vec<String> = match (focused, scan_truncated) {
        (true, true) => vec![
            format!(
                " {icon} Garden View {season_glyph} (capped at 2,500 files) [FOCUSED · ↑↓/jk move · Enter open/expand · a all · z zoom · Esc chat] "
            ),
            format!(
                " {icon} Garden View {season_glyph} (capped 2,500) [FOCUSED · ↑↓/jk · Enter · a all · z zoom · Esc] "
            ),
            format!(
                " {icon} Garden View {season_glyph} (capped) [FOCUSED · ↑↓/jk · Enter · a · z zoom · Esc] "
            ),
            format!(
                " {icon} Garden View {season_glyph} (capped) [FOCUSED · ↑↓/jk · Enter · z · Esc] "
            ),
            format!(" {icon} Garden View (capped) [FOCUSED: ↑↓·Enter·Esc] "),
            format!(" {icon} Garden (capped) [FOCUSED: ↑↓·Enter·Esc] "),
            "*Garden View (cap) [↑↓·Esc]*".to_string(),
            "*Garden (cap)*".to_string(),
            "*Garden*".to_string(),
        ],
        (true, false) => vec![
            format!(
                " {icon} Garden View {season_glyph} [FOCUSED · ↑↓/jk move · Enter open/expand · a all · z zoom · Esc chat] "
            ),
            format!(
                " {icon} Garden View {season_glyph} [FOCUSED · ↑↓/jk · Enter open · a all · z zoom · Esc] "
            ),
            format!(
                " {icon} Garden View {season_glyph} [FOCUSED · ↑↓/jk · Enter · a · z zoom · Esc] "
            ),
            format!(" {icon} Garden View {season_glyph} [FOCUSED: ↑↓·Enter·z·Esc] "),
            format!(" {icon} Garden View [FOCUSED: ↑↓·Enter·z·Esc] "),
            "*Garden View [↑↓·Enter·Esc]*".to_string(),
            "*Garden [↑↓]*".to_string(),
            "*Garden*".to_string(),
        ],
        (false, true) => vec![
            format!(
                " {icon} Garden View {season_glyph} ({total_plants} files (capped at 2,500 files) · Tab or Ctrl+G to explore) "
            ),
            format!(
                " {icon} Garden View {season_glyph} ({total_plants} files, capped at 2,500 · Tab/Ctrl+G) "
            ),
            format!(" {icon} Garden View {season_glyph} ({total_plants}f, capped · Tab/Ctrl+G) "),
            format!(" {icon} Garden {season_glyph} ({total_plants}f, capped · Tab/Ctrl+G) "),
            " Garden View (capped·Ctrl+G) ".to_string(),
            format!(" Garden View ({total_plants}f, cap) "),
            " Garden (cap) ".to_string(),
            " Garden ".to_string(),
        ],
        (false, false) => vec![
            format!(
                " {icon} Garden View {season_glyph} ({total_plants} files · Tab or Ctrl+G to explore) "
            ),
            format!(" {icon} Garden View {season_glyph} ({total_plants}f · Tab/Ctrl+G) "),
            format!(" {icon} Garden View ({total_plants}f · Ctrl+G) "),
            format!(" Garden View ({total_plants}f · Ctrl+G) "),
            format!(" Garden View ({total_plants}f) "),
            format!(" Garden ({total_plants}f) "),
            " Garden ".to_string(),
        ],
    };

    if let Some(chosen) = candidates
        .into_iter()
        .map(|cand| {
            if ascii {
                crate::ui::theme::sanitize_for_ascii(&cand)
            } else {
                cand
            }
        })
        .find(|cand| UnicodeWidthStr::width(cand.as_str()) <= max_cols)
    {
        return chosen;
    }

    let fallback = match (focused, scan_truncated) {
        (true, true) => "*Garden (cap)*",
        (true, false) => "*Garden*",
        (false, true) => " Garden (cap) ",
        (false, false) => " Garden ",
    };
    let normalized_fallback = if ascii {
        crate::ui::theme::sanitize_for_ascii(fallback)
    } else {
        fallback.to_string()
    };
    truncate_to_display_width(&normalized_fallback, max_cols)
}

/// Render the garden view pane (standalone function for integration)
pub fn render_garden_view(frame: &mut Frame, area: Rect, view: &mut GardenView, focused: bool) {
    view.set_focused(focused);
    if view.is_reduced_motion() {
        view.animation_frame = 0;
    } else {
        view.tick();
    }
    view.render(frame, area);
}

/// Render the garden view pane honoring an explicit [`TerminalAccessibilityProfile`]
/// (skipping animation ticks under `profile.reduced_motion` and rendering ASCII chrome
/// while preserving UTF-8 filenames byte-for-byte under `profile.ascii_only`).
pub fn render_garden_view_with_profile(
    frame: &mut Frame,
    area: Rect,
    view: &mut GardenView,
    focused: bool,
    profile: &TerminalAccessibilityProfile,
) {
    view.set_focused(focused);
    if profile.reduced_motion || view.is_reduced_motion() {
        view.animation_frame = 0;
    } else {
        view.tick();
    }
    view.render_with_profile(frame, area, profile);
}

#[cfg(test)]
mod title_width_tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn garden_titles_fit_display_width_across_all_panes_and_states() {
        let widths = [0u16, 1, 4, 10, 20, 32, 48, 52, 74, 80, 96, 120];
        let glyphs = ["🌱", "☀️", "🍂", "❄️"];
        let counts = [0usize, 2, 2_500];

        for &ascii in &[false, true] {
            let glyphs: &[&str] = if ascii {
                &["[spr]", "[sum]", "[aut]", "[win]", "[g]"]
            } else {
                &glyphs
            };
            for &width in &widths {
                let max_cols = width.saturating_sub(2) as usize;
                for &focused in &[false, true] {
                    for &scan_truncated in &[false, true] {
                        for &glyph in glyphs {
                            for &count in &counts {
                                let title = select_garden_block_title_for(
                                    width,
                                    focused,
                                    glyph,
                                    count,
                                    scan_truncated,
                                    ascii,
                                );
                                let actual_w = UnicodeWidthStr::width(title.as_str());
                                assert!(
                                    actual_w <= max_cols,
                                    "title {title:?} display width {actual_w} > max_cols {max_cols} (area.width={width}, focused={focused}, scan_truncated={scan_truncated}, ascii={ascii})"
                                );
                                if ascii {
                                    assert!(
                                        title.is_ascii(),
                                        "ascii garden title must be pure 7-bit ASCII: {title:?}"
                                    );
                                } else {
                                    assert_eq!(
                                        title,
                                        select_garden_block_title(
                                            width,
                                            focused,
                                            glyph,
                                            count,
                                            scan_truncated
                                        )
                                    );
                                }
                                if width >= 20 && scan_truncated {
                                    assert!(
                                        title.contains("cap"),
                                        "capped garden title at width {width} (ascii={ascii}) must retain cap indicator: {title:?}"
                                    );
                                }
                                if width >= 32 && focused {
                                    let has_arrows = if ascii {
                                        title.contains("^v")
                                    } else {
                                        title.contains("↑↓")
                                    };
                                    assert!(
                                        has_arrows && title.contains("Esc"),
                                        "focused garden title at width {width} (ascii={ascii}) must retain unclipped key hints: {title:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // Verify Ratatui renders the 32-col dashboard pane and 80-col zoom pane without clipping
        // across ambient, explicit Unicode, and explicit `--ascii` profiles.
        for &(width, focused, scan_truncated) in &[
            (32u16, false, true),
            (32u16, true, true),
            (80u16, false, true),
            (80u16, true, true),
            (80u16, true, false),
        ] {
            let mut garden = DigitalGarden {
                project_name: "p".into(),
                beds: std::collections::HashMap::new(),
                total_plants: 2_500,
                total_lines: 50_000,
                season: crate::ui::garden::Season::Summer,
                scan_truncated,
            };
            let mut bed = crate::ui::garden::GardenBed::new("src");
            bed.add_plant(GardenPlant {
                path: "src/lib.rs".into(),
                name: "lib.rs".into(),
                extension: "rs".into(),
                lines: 42,
                age_days: 1,
                last_tended_days: 0,
                growth_stage: GrowthStage::Seedling,
                plant_type: PlantType::Flower,
            });
            garden.beds.insert("src".into(), bed);

            for profile_opt in [
                None,
                Some(TerminalAccessibilityProfile::for_test(
                    false,
                    false,
                    false,
                    width as usize,
                )),
                Some(TerminalAccessibilityProfile::for_test(
                    true,
                    true,
                    true,
                    width as usize,
                )),
            ] {
                let mut view = GardenView::new();
                view.set_garden(garden.clone());
                let mut term = Terminal::new(TestBackend::new(width, 8)).unwrap();
                term.draw(|f| match &profile_opt {
                    Some(prof) => {
                        render_garden_view_with_profile(f, f.area(), &mut view, focused, prof)
                    }
                    None => render_garden_view(f, f.area(), &mut view, focused),
                })
                .unwrap();
                let top_row: String = (0..width)
                    .map(|x| term.backend().buffer()[(x, 0)].symbol())
                    .collect();
                if scan_truncated {
                    assert!(
                        top_row.contains("cap"),
                        "top border at width={width} focused={focused} clipped cap note: {top_row:?}"
                    );
                }
                if focused {
                    assert!(
                        top_row.contains("Esc]") || top_row.contains("Esc]*"),
                        "top border at width={width} clipped closing key hint: {top_row:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn garden_view_reduced_motion_freezes_static_frame_across_ticks_and_ascii_preserves_utf8_filenames(
    ) {
        let mut garden = DigitalGarden {
            project_name: "p".into(),
            beds: std::collections::HashMap::new(),
            total_plants: 2,
            total_lines: 142,
            season: crate::ui::garden::Season::Spring,
            scan_truncated: false,
        };
        let mut bed = crate::ui::garden::GardenBed::new("src");
        bed.add_plant(GardenPlant {
            path: "src/café_日本語.rs".into(),
            name: "café_日本語.rs".into(),
            extension: "rs".into(),
            lines: 100,
            age_days: 2,
            last_tended_days: 0,
            growth_stage: GrowthStage::Established,
            plant_type: PlantType::Flower,
        });
        bed.add_plant(GardenPlant {
            path: "src/Привет.rs".into(),
            name: "Привет.rs".into(),
            extension: "rs".into(),
            lines: 42,
            age_days: 1,
            last_tended_days: 0,
            growth_stage: GrowthStage::Seedling,
            plant_type: PlantType::Herb,
        });
        garden.beds.insert("src".into(), bed);

        let mut view = GardenView::new().with_reduced_motion(true);
        view.set_garden(garden);
        view.expand_selected();
        view.mark_changed("src/café_日本語.rs");

        let rm_profile = TerminalAccessibilityProfile::for_test(false, false, true, 90);
        let mut baseline_snapshot = String::new();
        for step in 0..24usize {
            view.animation_frame = (step % 4) as u8;
            view.last_animation = Instant::now() - std::time::Duration::from_millis(500);
            view.tick();
            assert_eq!(
                view.animation_frame, 0,
                "reduced_motion must freeze animation_frame at 0"
            );

            let mut term = Terminal::new(TestBackend::new(90, 18)).unwrap();
            term.draw(|f| {
                render_garden_view_with_profile(f, f.area(), &mut view, true, &rm_profile)
            })
            .unwrap();
            let snap: String = term
                .backend()
                .buffer()
                .content()
                .iter()
                .map(|c| c.symbol())
                .collect();
            if step == 0 {
                baseline_snapshot = snap;
            } else {
                assert_eq!(
                    snap, baseline_snapshot,
                    "rendered GardenView buffer must remain bit-identical across ticks under reduced_motion"
                );
            }
        }

        // Also verify `ascii_only = true` renders `+ - |` ASCII chrome while preserving UTF-8 filenames byte-for-byte!
        let ascii_profile = TerminalAccessibilityProfile::for_test(true, true, true, 90);
        view.select_next(); // focus `café_日本語.rs` so both Tree and Details display it
        let mut ascii_term = Terminal::new(TestBackend::new(90, 18)).unwrap();
        ascii_term
            .draw(|f| render_garden_view_with_profile(f, f.area(), &mut view, true, &ascii_profile))
            .unwrap();
        let mut rows = String::new();
        let buf = ascii_term.backend().buffer();
        for y in 0..buf.area.height {
            let mut x = 0u16;
            while x < buf.area.width {
                let sym = buf[(x, y)].symbol();
                rows.push_str(sym);
                let w = UnicodeWidthStr::width(sym).max(1) as u16;
                x = x.saturating_add(w);
            }
            rows.push('\n');
        }
        assert!(
            rows.contains("café_日本語.rs") && rows.contains("Привет.rs"),
            "GardenView under ascii_only must preserve UTF-8 filenames byte-for-byte:\n{rows}"
        );
        assert!(
            rows.starts_with('+'),
            "GardenView under ascii_only must draw `+ - |` ASCII borders:\n{rows}"
        );
        let chrome_only = rows
            .replace("café_日本語.rs", "f1.rs")
            .replace("Привет.rs", "f2.rs");
        assert!(
            chrome_only.is_ascii(),
            "all GardenView chrome outside filenames must be pure 7-bit ASCII:\n{chrome_only}"
        );
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/ui/tui/garden_view/garden_view_test.rs"]
mod tests;
