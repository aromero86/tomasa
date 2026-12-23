//! Tiling, Hyprland's dwindle style: a binary tree of splits whose leaves are
//! terminals. A new terminal splits the focused one, side by side when that
//! tile is wider than tall and stacked otherwise.

use eframe::egui::{Pos2, Rect, Vec2};

pub type Id = u64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    /// Children side by side.
    Row,
    /// Children one above the other.
    Column,
}

#[derive(Debug)]
pub enum Node {
    Leaf(Id),
    Split { axis: Axis, ratio: f32, a: Box<Node>, b: Box<Node> },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// A splitter between two tiles, to drag: the path to its split in the tree,
/// the gap it occupies and the rect of the whole split.
pub struct Handle {
    pub path: Vec<bool>,
    pub axis: Axis,
    pub gap: Rect,
    pub area: Rect,
}

impl Node {
    pub fn leaves(&self, out: &mut Vec<Id>) {
        match self {
            Node::Leaf(id) => out.push(*id),
            Node::Split { a, b, .. } => {
                a.leaves(out);
                b.leaves(out);
            }
        }
    }

    pub fn contains(&self, id: Id) -> bool {
        match self {
            Node::Leaf(x) => *x == id,
            Node::Split { a, b, .. } => a.contains(id) || b.contains(id),
        }
    }

    /// Splits the leaf `target` in two, the new tile `id` second.
    pub fn insert(&mut self, target: Id, id: Id, axis: Axis) -> bool {
        match self {
            Node::Leaf(x) if *x == target => {
                let old = std::mem::replace(self, Node::Leaf(0));
                *self = Node::Split { axis, ratio: 0.5, a: Box::new(old), b: Box::new(Node::Leaf(id)) };
                true
            }
            Node::Leaf(_) => false,
            Node::Split { a, b, .. } => a.insert(target, id, axis) || b.insert(target, id, axis),
        }
    }

    /// Takes the leaf `id` out; its sibling takes the whole split. Returns the
    /// tree left, `None` when it was the last leaf.
    pub fn remove(self, id: Id) -> Option<Node> {
        match self {
            Node::Leaf(x) if x == id => None,
            Node::Leaf(_) => Some(self),
            Node::Split { axis, ratio, a, b } => match (a.remove(id), b.remove(id)) {
                (Some(a), Some(b)) => Some(Node::Split { axis, ratio, a: Box::new(a), b: Box::new(b) }),
                (Some(n), None) | (None, Some(n)) => Some(n),
                (None, None) => None,
            },
        }
    }

    pub fn swap(&mut self, x: Id, y: Id) {
        match self {
            Node::Leaf(id) if *id == x => *id = y,
            Node::Leaf(id) if *id == y => *id = x,
            Node::Leaf(_) => {}
            Node::Split { a, b, .. } => {
                a.swap(x, y);
                b.swap(x, y);
            }
        }
    }

    /// Flips the split right above the leaf `id`: side by side ↔ stacked.
    pub fn toggle_split(&mut self, id: Id) -> bool {
        match self {
            Node::Leaf(_) => false,
            Node::Split { axis, a, b, .. } => {
                let direct = matches!(**a, Node::Leaf(x) if x == id) || matches!(**b, Node::Leaf(x) if x == id);
                if direct {
                    *axis = if *axis == Axis::Row { Axis::Column } else { Axis::Row };
                    true
                } else {
                    a.toggle_split(id) || b.toggle_split(id)
                }
            }
        }
    }

    /// Grows (or shrinks, with a negative `delta`) the leaf `id` along `axis`,
    /// by moving the nearest splitter of that axis above it.
    pub fn resize(&mut self, id: Id, axis: Axis, delta: f32) -> bool {
        match self {
            Node::Leaf(_) => false,
            Node::Split { axis: ax, ratio, a, b } => {
                let in_a = a.contains(id);
                let in_b = !in_a && b.contains(id);
                if !in_a && !in_b {
                    return false;
                }
                let deeper = if in_a { a.resize(id, axis, delta) } else { b.resize(id, axis, delta) };
                if deeper {
                    return true;
                }
                if *ax == axis {
                    let d = if in_a { delta } else { -delta };
                    *ratio = (*ratio + d).clamp(0.1, 0.9);
                    true
                } else {
                    false
                }
            }
        }
    }

    pub fn set_ratio(&mut self, path: &[bool], value: f32) {
        if let Node::Split { ratio, a, b, .. } = self {
            match path.split_first() {
                None => *ratio = value.clamp(0.1, 0.9),
                Some((false, rest)) => a.set_ratio(rest, value),
                Some((true, rest)) => b.set_ratio(rest, value),
            }
        }
    }

    /// Lays the tree out in `rect`, leaving `gap` between tiles.
    pub fn layout(&self, rect: Rect, gap: f32, tiles: &mut Vec<(Id, Rect)>, handles: &mut Vec<Handle>, path: &mut Vec<bool>) {
        match self {
            Node::Leaf(id) => tiles.push((*id, rect)),
            Node::Split { axis, ratio, a, b } => {
                let (ra, g, rb) = split_rect(rect, *axis, *ratio, gap);
                handles.push(Handle { path: path.clone(), axis: *axis, gap: g, area: rect });
                path.push(false);
                a.layout(ra, gap, tiles, handles, path);
                path.pop();
                path.push(true);
                b.layout(rb, gap, tiles, handles, path);
                path.pop();
            }
        }
    }
}

fn split_rect(r: Rect, axis: Axis, ratio: f32, gap: f32) -> (Rect, Rect, Rect) {
    match axis {
        Axis::Row => {
            let w = (r.width() - gap).max(0.0);
            let x = (r.left() + w * ratio).round();
            (
                Rect::from_min_max(r.min, Pos2::new(x, r.bottom())),
                Rect::from_min_max(Pos2::new(x, r.top()), Pos2::new(x + gap, r.bottom())),
                Rect::from_min_max(Pos2::new(x + gap, r.top()), r.max),
            )
        }
        Axis::Column => {
            let h = (r.height() - gap).max(0.0);
            let y = (r.top() + h * ratio).round();
            (
                Rect::from_min_max(r.min, Pos2::new(r.right(), y)),
                Rect::from_min_max(Pos2::new(r.left(), y), Pos2::new(r.right(), y + gap)),
                Rect::from_min_max(Pos2::new(r.left(), y + gap), r.max),
            )
        }
    }
}

/// Dwindle: split along the tile's longer side. Terminal cells are about
/// twice as tall as wide, so a tile has to be clearly wide to go side by side.
pub fn axis_for(rect: Option<Rect>) -> Axis {
    match rect {
        Some(r) if r.height() > r.width() * 0.9 => Axis::Column,
        _ => Axis::Row,
    }
}

/// The tile next to `from` in direction `dir`: of those on that side and
/// overlapping it across, the nearest; ties go to the one most aligned.
pub fn neighbour(tiles: &[(Id, Rect)], from: Id, dir: Dir) -> Option<Id> {
    let cur = tiles.iter().find(|(id, _)| *id == from)?.1;
    let eps = 1.0;
    tiles
        .iter()
        .filter(|(id, _)| *id != from)
        .filter_map(|(id, r)| {
            let (dist, overlap) = match dir {
                Dir::Left => (cur.left() - r.right(), overlap(cur.y_range(), r.y_range())),
                Dir::Right => (r.left() - cur.right(), overlap(cur.y_range(), r.y_range())),
                Dir::Up => (cur.top() - r.bottom(), overlap(cur.x_range(), r.x_range())),
                Dir::Down => (r.top() - cur.bottom(), overlap(cur.x_range(), r.x_range())),
            };
            (dist >= -eps && overlap > 0.0).then_some((*id, dist, overlap))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(b.2.total_cmp(&a.2)))
        .map(|(id, _, _)| id)
}

fn overlap(a: eframe::egui::Rangef, b: eframe::egui::Rangef) -> f32 {
    (a.max.min(b.max) - a.min.max(b.min)).max(0.0)
}

pub fn ratio_at(pos: Pos2, area: Rect, axis: Axis) -> f32 {
    let Vec2 { x, y } = pos - area.min;
    match axis {
        Axis::Row => x / area.width().max(1.0),
        Axis::Column => y / area.height().max(1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiles(n: &Node) -> Vec<(Id, Rect)> {
        let mut t = Vec::new();
        n.layout(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 500.0)), 0.0, &mut t, &mut Vec::new(), &mut Vec::new());
        t
    }

    #[test]
    fn dwindle_insert_and_remove() {
        let mut root = Node::Leaf(1);
        root.insert(1, 2, Axis::Row);
        root.insert(2, 3, Axis::Column);
        let mut ids = Vec::new();
        root.leaves(&mut ids);
        assert_eq!(ids, vec![1, 2, 3]);
        let t = tiles(&root);
        assert_eq!(neighbour(&t, 1, Dir::Right), Some(2));
        assert_eq!(neighbour(&t, 2, Dir::Down), Some(3));
        assert_eq!(neighbour(&t, 3, Dir::Left), Some(1));
        assert_eq!(neighbour(&t, 1, Dir::Left), None);
        let root = root.remove(2).unwrap();
        let mut ids = Vec::new();
        root.leaves(&mut ids);
        assert_eq!(ids, vec![1, 3]);
        assert!(root.remove(1).unwrap().remove(3).is_none());
    }

    #[test]
    fn resize_moves_the_nearest_matching_splitter() {
        let mut root = Node::Leaf(1);
        root.insert(1, 2, Axis::Row);
        root.insert(2, 3, Axis::Column);
        assert!(root.resize(3, Axis::Row, 0.1));
        if let Node::Split { ratio, .. } = root {
            assert!((ratio - 0.4).abs() < 1e-6, "tile 3 is on the right: growing it moves the splitter left");
        }
    }
}
