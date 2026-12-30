#![forbid(unsafe_code)]

mod accessibility;
mod action;
mod arena;
mod block;
mod signal;
mod style;

pub use accessibility::{Accessibility, AccessibilityRole, LiveRegion};
pub use action::Action;
pub use arena::ArenaFull;
pub use block::{Block, BlockKind};
pub use signal::{
    GpuSignal, GpuSignalLease, GpuSignalSubscription, Signal, SignalLease, SignalSubscription,
};
pub use style::{
    Alignment, Color, Dimension, EdgeInsets, Justify, Layout, LayoutDirection, Style, Variant,
};

#[cfg(test)]
mod tests {
    use super::{
        Accessibility, AccessibilityRole, Action, Block, BlockKind, Color, EdgeInsets, Layout,
        LayoutDirection, Style,
    };
    use std::sync::{Arc, Mutex};

    #[test]
    fn block_tree_keeps_layout_style_and_typed_payload() {
        let root = Block::container(
            BlockKind::Row,
            [Block::new(BlockKind::Text).with_payload(String::from("hello"))],
        )
        .with_layout(Layout {
            direction: LayoutDirection::Row,
            gap: 12.0,
            padding: EdgeInsets::all(8.0),
            ..Layout::default()
        })
        .with_style(Style {
            background: Some(Color::rgb(10, 20, 30)),
            ..Style::default()
        });

        assert_eq!(root.kind(), BlockKind::Row);
        assert_eq!(root.layout().gap, 12.0);
        assert_eq!(
            root.children()[0].payload::<String>().map(String::as_str),
            Some("hello")
        );
        assert_eq!(root.style().background, Some(Color::rgb(10, 20, 30)));
    }

    #[test]
    fn block_carries_accessibility_metadata_without_renderer_types() {
        let block = Block::new(BlockKind::Text).with_accessibility(
            Accessibility::new(AccessibilityRole::Heading)
                .label("Project overview")
                .heading_level(1),
        );
        assert_eq!(
            block.accessibility().unwrap().label_text(),
            Some("Project overview")
        );
        assert_eq!(
            block.accessibility().unwrap().heading_level_value(),
            Some(1)
        );
    }

    #[test]
    fn action_is_cloneable_and_invocable() {
        let called = Arc::new(Mutex::new(false));
        let called_by_action = Arc::clone(&called);
        let action = Action::new(move || {
            *called_by_action
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
        });
        let cloned = action.clone();
        cloned.invoke();
        assert!(
            *called
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        );
    }
}
