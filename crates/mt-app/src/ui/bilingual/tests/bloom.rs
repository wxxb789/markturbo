//! The bilingual bloom's animated opacity, read from the binding it mounts.

use std::sync::{Arc, Mutex};

use nsh_core::{
    MountItem,
    animation::{AnimationProp, Animator},
};
use nsh_testing::Headless;

use crate::ui::motion;

/// The opacity the bloom plate for `bilingual-bloom` computes after the
/// observed animation batches reach [`motion::IGNITE_MS`].
pub(super) fn bloom_opacity(app: &Headless, batches: &Arc<Mutex<Vec<MountItem>>>) -> Option<f32> {
    let id = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("bilingual-bloom"))?
        .id;
    let node = {
        let batches = batches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        batches.iter().rev().find_map(|item| match item {
            MountItem::AnimationBindings {
                id: bound,
                bindings,
            } if *bound == id => bindings.iter().find_map(|(property, node)| {
                matches!(property, AnimationProp::Opacity).then_some(*node)
            }),
            _ => None,
        })?
    };
    let mut animator = Animator::default();
    {
        let batches = batches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for item in batches.iter() {
            animator.apply(item);
        }
    }
    animator.tick(16.0);
    animator.tick(f64::from(motion::IGNITE_MS));
    Some(animator.value(node))
}
