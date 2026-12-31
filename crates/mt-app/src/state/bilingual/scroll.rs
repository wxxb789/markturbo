//! Block-anchor scroll alignment for the two bilingual panes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Which side of the bilingual surface an offset belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BilingualSide {
    Left,
    Right,
}

impl BilingualSide {
    pub fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }
}

/// One top-level block's place in a pane's scrollable content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub start: f32,
    pub height: f32,
}

/// The two panes' anchors and the one-shot suppression that keeps a
/// programmatic scroll from echoing back.
#[derive(Clone)]
pub struct BilingualScroll {
    anchors: Rc<RefCell<[Vec<Anchor>; 2]>>,
    suppress: Rc<Cell<[bool; 2]>>,
    syncs: Rc<Cell<u64>>,
    feedback: Rc<Cell<u64>>,
}

impl Default for BilingualScroll {
    fn default() -> Self {
        Self {
            anchors: Rc::new(RefCell::new([Vec::new(), Vec::new()])),
            suppress: Rc::new(Cell::new([false; 2])),
            syncs: Rc::new(Cell::new(0)),
            feedback: Rc::new(Cell::new(0)),
        }
    }
}

impl BilingualScroll {
    pub fn reset(&self) {
        self.anchors.borrow_mut().iter_mut().for_each(Vec::clear);
        self.suppress.set([false; 2]);
        self.syncs.set(0);
        self.feedback.set(0);
    }

    pub fn record_anchor(&self, side: BilingualSide, index: usize, start: f32, height: f32) {
        if !start.is_finite() || !height.is_finite() || height <= 0.0 {
            return;
        }
        let mut anchors = self.anchors.borrow_mut();
        let list = &mut anchors[side.index()];
        if list.len() <= index {
            list.resize(
                index + 1,
                Anchor {
                    start: 0.0,
                    height: 0.0,
                },
            );
        }
        let anchor = Anchor {
            start: start.max(0.0),
            height,
        };
        if list[index] != anchor {
            list[index] = anchor;
        }
    }

    /// Record `offset` as `side`'s position and return the other pane's target
    /// when this move leads. A programmatic move is echoed back once and
    /// ignored, so the panes cannot drive each other.
    pub fn sync(
        &self,
        side: BilingualSide,
        offset: f32,
        reduced_motion: bool,
    ) -> Option<(BilingualSide, f32, bool)> {
        if !offset.is_finite() {
            return None;
        }
        if self.take_suppressed(side) {
            return None;
        }
        let index = side.index();
        let target_side = side.other();
        let anchors = self.anchors.borrow();
        let target = map_offset(
            offset.max(0.0),
            &anchors[index],
            &anchors[target_side.index()],
        )?;
        drop(anchors);
        self.suppress_target(target_side);
        let animated = !reduced_motion;
        self.syncs.set(self.syncs.get().saturating_add(1));
        Some((target_side, target, animated))
    }

    /// Consume the one programmatic echo for `side`.
    pub fn take_suppressed(&self, side: BilingualSide) -> bool {
        let mut suppress = self.suppress.get();
        if !suppress[side.index()] {
            return false;
        }
        suppress[side.index()] = false;
        self.suppress.set(suppress);
        self.feedback.set(self.feedback.get().saturating_add(1));
        true
    }

    /// Map the mounted editor's source line through the block start lines to
    /// the translated pane's anchor offset.
    pub fn sync_editor_line(
        &self,
        line: u32,
        lines: &[u32],
        target: BilingualSide,
        reduced_motion: bool,
    ) -> Option<(BilingualSide, f32, bool)> {
        let anchors = self.anchors.borrow();
        let target_anchors = anchors.get(target.index())?;
        if lines.len() != target_anchors.len() || lines.is_empty() {
            return None;
        }
        let index = lines.iter().rposition(|start| *start <= line)?;
        let start = lines[index];
        let end = lines
            .get(index + 1)
            .copied()
            .unwrap_or(start.saturating_add(1));
        let span = end.saturating_sub(start).max(1);
        let ratio = (line.saturating_sub(start) as f32 / span as f32).clamp(0.0, 1.0);
        let anchor = target_anchors[index];
        if anchor.height <= 0.0 {
            return None;
        }
        let offset = anchor.start + ratio * anchor.height;
        drop(anchors);
        self.suppress_target(target);
        self.syncs.set(self.syncs.get().saturating_add(1));
        Some((target, offset, !reduced_motion))
    }

    /// Map a translated-pane offset back to the source line that leads it.
    pub fn line_at_offset(&self, offset: f32, lines: &[u32], target: BilingualSide) -> Option<u32> {
        if !offset.is_finite() {
            return None;
        }
        let anchors = self.anchors.borrow();
        let target_anchors = anchors.get(target.index())?;
        if lines.len() != target_anchors.len() || lines.is_empty() {
            return None;
        }
        let offset = offset.max(0.0);
        let index = target_anchors
            .iter()
            .enumerate()
            .find(|(index, anchor)| {
                anchor.height > 0.0
                    && (offset < anchor.start + anchor.height
                        || (*index + 1 == target_anchors.len() && offset >= anchor.start))
            })
            .map(|(index, _)| index)
            .unwrap_or(target_anchors.len() - 1);
        let anchor = target_anchors[index];
        if anchor.height <= 0.0 {
            return None;
        }
        let start = lines[index];
        let end = lines
            .get(index + 1)
            .copied()
            .unwrap_or(start.saturating_add(1));
        let span = end.saturating_sub(start).max(1);
        let ratio = ((offset - anchor.start) / anchor.height).clamp(0.0, 1.0);
        Some(start.saturating_add((ratio * span as f32).round() as u32))
    }

    fn suppress_target(&self, side: BilingualSide) {
        let mut suppress = self.suppress.get();
        suppress[side.index()] = true;
        self.suppress.set(suppress);
    }
}

/// Map a content offset through paired block anchors, interpolating inside the
/// block that contains it.
pub fn map_offset(offset: f32, from: &[Anchor], to: &[Anchor]) -> Option<f32> {
    if from.len() != to.len() || from.is_empty() {
        return None;
    }
    if offset <= from[0].start {
        return Some(to[0].start);
    }
    for index in 0..from.len() {
        let anchor = from[index];
        if anchor.height <= 0.0 {
            continue;
        }
        let end = anchor.start + anchor.height;
        let last = index + 1 == from.len();
        if offset < end || (last && offset >= anchor.start) {
            let ratio = ((offset - anchor.start) / anchor.height).clamp(0.0, 1.0);
            let target = to[index];
            return Some(target.start + ratio * target.height);
        }
    }
    let last = from.len() - 1;
    Some(to[last].start + to[last].height)
}
