//! Panes as niri lays out windows: columns on a strip that scrolls sideways.
//! Opening a pane never shrinks the others; each column keeps its own width,
//! and the view scrolls so the focused one is always in full sight.

use eframe::egui::{Pos2, Rect, Vec2};

pub type Id = u64;

/// The widths `Mod+R` cycles through, as fractions of the view.
pub const PRESETS: [f32; 4] = [1.0 / 3.0, 0.5, 2.0 / 3.0, 1.0];
pub const DEFAULT_WIDTH: f32 = 0.5;
const MIN_WIDTH: f32 = 0.15;

#[derive(Clone, Debug)]
pub struct Column {
    pub id: Id,
    /// Fraction of the view's width.
    pub width: f32,
    /// The width before `Mod+F` maximized it, to go back to.
    pub restore: Option<f32>,
}

#[derive(Default)]
pub struct Strip {
    pub columns: Vec<Column>,
    pub focused: Option<Id>,
    /// Where the view starts on the strip, in points: the target the
    /// animation heads to.
    pub scroll: f32,
}

impl Strip {
    pub fn index(&self, id: Id) -> Option<usize> {
        self.columns.iter().position(|c| c.id == id)
    }

    fn focused_index(&self) -> Option<usize> {
        self.focused.and_then(|f| self.index(f))
    }

    /// A new column right of the focused one, focused.
    pub fn insert(&mut self, id: Id) {
        let at = self.focused_index().map(|i| i + 1).unwrap_or(self.columns.len());
        self.columns.insert(at, Column { id, width: DEFAULT_WIDTH, restore: None });
        self.focused = Some(id);
    }

    /// Takes a column out; the focus goes to its left neighbour, as in niri,
    /// or to the right one when it was the first.
    pub fn remove(&mut self, id: Id) {
        let Some(i) = self.index(id) else { return };
        self.columns.remove(i);
        if self.focused == Some(id) {
            self.focused = if self.columns.is_empty() {
                None
            } else {
                Some(self.columns[i.saturating_sub(1).min(self.columns.len() - 1)].id)
            };
        }
    }

    /// Moves the focus `delta` columns; stops at the ends.
    pub fn focus_step(&mut self, delta: i32) {
        if let Some(i) = self.focused_index() {
            let j = (i as i32 + delta).clamp(0, self.columns.len() as i32 - 1) as usize;
            self.focused = Some(self.columns[j].id);
        }
    }

    pub fn focus_edge(&mut self, last: bool) {
        let c = if last { self.columns.last() } else { self.columns.first() };
        self.focused = c.map(|c| c.id);
    }

    /// Moves the focused column `delta` places along the strip.
    pub fn move_focused(&mut self, delta: i32) {
        if let Some(i) = self.focused_index() {
            let j = (i as i32 + delta).clamp(0, self.columns.len() as i32 - 1) as usize;
            let col = self.columns.remove(i);
            self.columns.insert(j, col);
        }
    }

    fn focused_mut(&mut self) -> Option<&mut Column> {
        let i = self.focused_index()?;
        self.columns.get_mut(i)
    }

    /// The next preset width up from the current one, wrapping round.
    pub fn cycle_width(&mut self) {
        if let Some(c) = self.focused_mut() {
            c.restore = None;
            c.width = PRESETS.iter().copied().find(|p| *p > c.width + 0.01).unwrap_or(PRESETS[0]);
        }
    }

    pub fn grow(&mut self, delta: f32) {
        if let Some(c) = self.focused_mut() {
            c.restore = None;
            c.width = (c.width + delta).clamp(MIN_WIDTH, 1.0);
        }
    }

    pub fn set_width(&mut self, id: Id, width: f32) {
        if let Some(i) = self.index(id) {
            self.columns[i].restore = None;
            self.columns[i].width = width.clamp(MIN_WIDTH, 1.0);
        }
    }

    /// Full width, or back to the width it had.
    pub fn toggle_maximize(&mut self) {
        if let Some(c) = self.focused_mut() {
            match c.restore.take() {
                Some(w) => c.width = w,
                None if c.width < 0.999 => {
                    c.restore = Some(c.width);
                    c.width = 1.0;
                }
                None => {}
            }
        }
    }

    /// Column widths in points for a view `view` wide, with `gap` between
    /// columns: two halves and their gap fill the view exactly.
    pub fn widths(&self, view: f32, gap: f32) -> Vec<f32> {
        self.columns.iter().map(|c| (c.width * (view + gap) - gap).round().max(40.0)).collect()
    }

    /// Scrolls just enough for the focused column to be in full sight, as
    /// niri does by default; a strip narrower than the view sits at the left.
    pub fn follow_focus(&mut self, view: f32, gap: f32) {
        let widths = self.widths(view, gap);
        let total: f32 = widths.iter().sum::<f32>() + gap * widths.len().saturating_sub(1) as f32;
        if total <= view {
            self.scroll = 0.0;
            return;
        }
        let Some(i) = self.focused_index() else { return };
        let x: f32 = widths[..i].iter().map(|w| w + gap).sum();
        let w = widths[i];
        if x < self.scroll {
            self.scroll = x;
        } else if x + w > self.scroll + view {
            self.scroll = x + w - view;
        }
        self.scroll = self.scroll.clamp(0.0, total - view);
    }

    /// Each column's rect for a view at `area`, scrolled by `scroll` (which
    /// may be mid-animation). Some fall partly or wholly outside the area.
    pub fn layout(&self, area: Rect, gap: f32, scroll: f32) -> Vec<(Id, Rect)> {
        let widths = self.widths(area.width(), gap);
        let mut x = area.left() - scroll;
        self.columns
            .iter()
            .zip(widths)
            .map(|(c, w)| {
                let r = Rect::from_min_size(Pos2::new(x.round(), area.top()), Vec2::new(w, area.height()));
                x += w + gap;
                (c.id, r)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_right_of_focus_and_closing_focuses_left() {
        let mut s = Strip::default();
        s.insert(1);
        s.insert(2);
        s.focus_step(-1);
        s.insert(3);
        let ids: Vec<Id> = s.columns.iter().map(|c| c.id).collect();
        assert_eq!(ids, vec![1, 3, 2]);
        s.remove(3);
        assert_eq!(s.focused, Some(1));
        s.remove(1);
        assert_eq!(s.focused, Some(2));
    }

    #[test]
    fn view_follows_the_focused_column() {
        let mut s = Strip::default();
        for id in 1..=4 {
            s.insert(id);
        }
        // Four halves on a 1000-wide view: the last one is in sight.
        s.follow_focus(1000.0, 0.0);
        assert_eq!(s.scroll, 1000.0);
        s.focus_edge(false);
        s.follow_focus(1000.0, 0.0);
        assert_eq!(s.scroll, 0.0);
        // One half alone sits at the left.
        let mut one = Strip::default();
        one.insert(1);
        one.follow_focus(1000.0, 0.0);
        assert_eq!(one.scroll, 0.0);
    }

    #[test]
    fn widths_cycle_and_maximize_restores() {
        let mut s = Strip::default();
        s.insert(1);
        s.cycle_width();
        assert!((s.columns[0].width - 2.0 / 3.0).abs() < 1e-6);
        s.toggle_maximize();
        assert_eq!(s.columns[0].width, 1.0);
        s.toggle_maximize();
        assert!((s.columns[0].width - 2.0 / 3.0).abs() < 1e-6);
        s.move_focused(5);
        assert_eq!(s.columns.len(), 1);
    }
}
