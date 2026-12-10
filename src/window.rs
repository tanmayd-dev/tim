//! Window & split tree management (horizontal/vertical splits, tabs, viewports).

use crate::buffer::Cursor;

#[derive(Debug, Clone)]
pub struct Window {
    pub id: usize,
    pub buffer_id: usize,
    pub cursor: Cursor,
    pub scroll_row: usize,
    pub scroll_col: usize,
    pub desired_col: usize,
}

impl Window {
    pub fn new(id: usize, buffer_id: usize) -> Self {
        Self {
            id,
            buffer_id,
            cursor: Cursor::default(),
            scroll_row: 0,
            scroll_col: 0,
            desired_col: 0,
        }
    }

    pub fn update_scroll(&mut self, height: usize, width: usize, scrolloff: usize, line_count: usize, wrap: bool) {
        if height == 0 || width == 0 {
            return;
        }
        // Cap effective scrolloff so top + bottom margins leave at least 1 row
        // (even heights would otherwise oscillate between two scroll_row values).
        let eff_off = scrolloff.min(height.saturating_sub(1) / 2);
        if line_count <= height {
            self.scroll_row = 0;
        } else {
            if self.cursor.row < self.scroll_row + eff_off {
                self.scroll_row = self.cursor.row.saturating_sub(eff_off);
            } else if self.cursor.row >= self.scroll_row + height - eff_off {
                self.scroll_row = (self.cursor.row + eff_off + 1).saturating_sub(height);
            }
            let max_scroll = line_count.saturating_sub(height);
            if self.scroll_row > max_scroll {
                self.scroll_row = max_scroll;
            }
        }

        if !wrap {
            if self.cursor.col < self.scroll_col {
                self.scroll_col = self.cursor.col;
            } else if self.cursor.col >= self.scroll_col + width {
                self.scroll_col = self.cursor.col + 1 - width;
            }
        } else {
            self.scroll_col = 0;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDir {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone)]
pub enum LayoutNode {
    Leaf(usize), // window_id
    Split {
        dir: SplitDir,
        ratio: f32, // 0.1..0.9 for first child
        first: Box<LayoutNode>,
        second: Box<LayoutNode>,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16, // includes statusline row at bottom
}

impl LayoutNode {
    pub fn collect_rects(&self, area: Rect, out: &mut Vec<(usize, Rect)>) {
        match self {
            LayoutNode::Leaf(win_id) => out.push((*win_id, area)),
            LayoutNode::Split { dir, ratio, first, second } => match dir {
                SplitDir::Vertical => {
                    let w1 = ((area.w as f32 * *ratio).round() as u16)
                        .max(4)
                        .min(area.w.saturating_sub(5));
                    let sep = if area.w > w1 + 1 { 1 } else { 0 };
                    let w2 = area.w.saturating_sub(w1 + sep);
                    first.collect_rects(Rect { x: area.x, y: area.y, w: w1, h: area.h }, out);
                    second.collect_rects(
                        Rect { x: area.x + w1 + sep, y: area.y, w: w2, h: area.h },
                        out,
                    );
                }
                SplitDir::Horizontal => {
                    let h1 = ((area.h as f32 * *ratio).round() as u16)
                        .max(2)
                        .min(area.h.saturating_sub(2));
                    let h2 = area.h.saturating_sub(h1);
                    first.collect_rects(Rect { x: area.x, y: area.y, w: area.w, h: h1 }, out);
                    second.collect_rects(
                        Rect { x: area.x, y: area.y + h1, w: area.w, h: h2 },
                        out,
                    );
                }
            },
        }
    }

    pub fn split_window(&mut self, target_id: usize, new_id: usize, dir: SplitDir, after: bool) -> bool {
        match self {
            LayoutNode::Leaf(id) if *id == target_id => {
                let a = Box::new(LayoutNode::Leaf(target_id));
                let b = Box::new(LayoutNode::Leaf(new_id));
                *self = LayoutNode::Split {
                    dir,
                    ratio: 0.5,
                    first: if after { a } else { b },
                    second: if after {
                        Box::new(LayoutNode::Leaf(new_id))
                    } else {
                        Box::new(LayoutNode::Leaf(target_id))
                    },
                };
                true
            }
            LayoutNode::Leaf(_) => false,
            LayoutNode::Split { first, second, .. } => {
                first.split_window(target_id, new_id, dir, after)
                    || second.split_window(target_id, new_id, dir, after)
            }
        }
    }

    pub fn remove_window(&mut self, target_id: usize) -> bool {
        match self {
            LayoutNode::Leaf(_) => false,
            LayoutNode::Split { first, second, .. } => {
                if let LayoutNode::Leaf(id) = **first {
                    if id == target_id {
                        *self = (**second).clone();
                        return true;
                    }
                }
                if let LayoutNode::Leaf(id) = **second {
                    if id == target_id {
                        *self = (**first).clone();
                        return true;
                    }
                }
                first.remove_window(target_id) || second.remove_window(target_id)
            }
        }
    }

    pub fn equalize(&mut self) {
        if let LayoutNode::Split { ratio, first, second, .. } = self {
            *ratio = 0.5;
            first.equalize();
            second.equalize();
        }
    }

    pub fn contains(&self, target_id: usize) -> bool {
        match self {
            LayoutNode::Leaf(id) => *id == target_id,
            LayoutNode::Split { first, second, .. } => {
                first.contains(target_id) || second.contains(target_id)
            }
        }
    }

    pub fn adjust_size(&mut self, target_id: usize, dir: SplitDir, delta: f32) -> bool {
        match self {
            LayoutNode::Leaf(_) => false,
            LayoutNode::Split { dir: sdir, ratio, first, second } => {
                if first.adjust_size(target_id, dir, delta)
                    || second.adjust_size(target_id, dir, delta)
                {
                    return true;
                }
                if *sdir == dir {
                    if first.contains(target_id) {
                        *ratio = (*ratio + delta).clamp(0.15, 0.85);
                        return true;
                    }
                    if second.contains(target_id) {
                        *ratio = (*ratio - delta).clamp(0.15, 0.85);
                        return true;
                    }
                }
                false
            }
        }
    }

    pub fn first_leaf(&self) -> usize {
        match self {
            LayoutNode::Leaf(id) => *id,
            LayoutNode::Split { first, .. } => first.first_leaf(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TabPage {
    pub layout: LayoutNode,
    pub active_window: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_update_scroll_idempotent_with_large_scrolloff() {
        for height in [1, 2, 3, 55, 56] {
            let line_count = 120;
            for row in 0..line_count {
                let mut win = Window::new(1, 1);
                win.cursor = Cursor { row, col: 0 };
                win.update_scroll(height, 80, 999, line_count, false);
                let first_scroll = win.scroll_row;
                win.update_scroll(height, 80, 999, line_count, false);
                assert_eq!(
                    win.scroll_row, first_scroll,
                    "scroll_row oscillated for height={height}, row={row}"
                );
            }
        }
    }
}
