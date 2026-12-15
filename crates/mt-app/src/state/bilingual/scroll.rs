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

    #[cfg(test)]
    pub fn syncs(&self) -> u64 {
        self.syncs.get()
    }

    #[cfg(test)]
    pub fn feedback(&self) -> u64 {
        self.feedback.get()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn anchors(pairs: &[(f32, f32)]) -> Vec<Anchor> {
        pairs
            .iter()
            .map(|(start, height)| Anchor {
                start: *start,
                height: *height,
            })
            .collect()
    }

    #[test]
    fn unequal_heights_stay_aligned_inside_a_block() {
        let left = anchors(&[(0.0, 100.0), (100.0, 200.0), (300.0, 50.0)]);
        let right = anchors(&[(0.0, 40.0), (40.0, 80.0), (120.0, 20.0)]);
        assert_eq!(map_offset(0.0, &left, &right), Some(0.0));
        assert_eq!(map_offset(50.0, &left, &right), Some(20.0));
        assert_eq!(map_offset(150.0, &left, &right), Some(60.0));
        assert_eq!(map_offset(300.0, &left, &right), Some(120.0));
        assert_eq!(map_offset(325.0, &left, &right), Some(130.0));
        assert_eq!(map_offset(400.0, &left, &right), Some(140.0));
    }

    #[test]
    fn mismatched_or_empty_anchor_sets_do_not_guess() {
        let one = anchors(&[(0.0, 10.0)]);
        let two = anchors(&[(0.0, 10.0), (10.0, 10.0)]);
        assert_eq!(map_offset(0.0, &one, &two), None);
        assert_eq!(map_offset(0.0, &[], &one), None);
    }

    #[test]
    fn a_programmatic_echo_is_ignored_and_counted() {
        let scroll = BilingualScroll::default();
        scroll.record_anchor(BilingualSide::Left, 0, 0.0, 100.0);
        scroll.record_anchor(BilingualSide::Right, 0, 0.0, 50.0);
        let (side, target, _) = scroll
            .sync(BilingualSide::Left, 40.0, false)
            .expect("a leader");
        assert_eq!(side, BilingualSide::Right);
        assert_eq!(target, 20.0);
        assert_eq!(scroll.syncs(), 1);
        assert_eq!(scroll.sync(BilingualSide::Right, 20.0, false), None);
        assert_eq!(scroll.feedback(), 1);
        assert_eq!(scroll.syncs(), 1);
        let (side, target, _) = scroll
            .sync(BilingualSide::Left, 60.0, false)
            .expect("the next leader");
        assert_eq!(side, BilingualSide::Right);
        assert!((target - 30.0).abs() < 0.001, "mapped to {target}");
        assert_eq!(scroll.syncs(), 2);
    }

    #[test]
    fn reduced_motion_is_reported_to_the_caller() {
        let scroll = BilingualScroll::default();
        scroll.record_anchor(BilingualSide::Left, 0, 0.0, 100.0);
        scroll.record_anchor(BilingualSide::Right, 0, 0.0, 50.0);
        let (_, _, animated) = scroll
            .sync(BilingualSide::Left, 1.0, true)
            .expect("a leader");
        assert!(!animated, "reduced motion asked for an animation");
    }

    #[test]
    fn editor_lines_map_through_the_right_anchors_and_back() {
        let scroll = BilingualScroll::default();
        scroll.record_anchor(BilingualSide::Right, 0, 0.0, 40.0);
        scroll.record_anchor(BilingualSide::Right, 1, 40.0, 80.0);
        scroll.record_anchor(BilingualSide::Right, 2, 120.0, 20.0);
        let lines = [0, 4, 9];
        let (side, target, _) = scroll
            .sync_editor_line(7, &lines, BilingualSide::Right, false)
            .expect("a line target");
        assert_eq!(side, BilingualSide::Right);
        assert!((target - 88.0).abs() < 0.001, "mapped to {target}");
        assert_eq!(
            scroll.line_at_offset(104.0, &lines, BilingualSide::Right),
            Some(8)
        );
    }
}
