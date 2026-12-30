use crate::{Accessibility, Layout, Style};
use std::any::Any;
use std::fmt;
use std::sync::Arc;

/// Stable semantic node kinds understood by the UI toolkit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockKind {
    Empty,
    Row,
    Column,
    Stack,
    Card,
    Text,
    Button,
    Input,
    Toggle,
    Slider,
    Select,
    Modal,
    /// Compound page navigation with a signal-backed selected page.
    Navigation,
    /// Horizontal, signal-backed tab strip with one active page.
    Tabs,
    Viewport3D,
    Custom,
}

/// Renderer-independent UI tree node.
///
/// `payload` is type-erased so higher-level crates can attach block-specific
/// props and callbacks without making `ui_core` depend on GPUI or wgpu.
#[derive(Clone)]
pub struct Block {
    kind: BlockKind,
    key: Option<u64>,
    layout: Layout,
    style: Style,
    children: Vec<Block>,
    payload: Option<Arc<dyn Any + Send + Sync + 'static>>,
    accessibility: Option<Accessibility>,
}

impl Block {
    pub fn new(kind: BlockKind) -> Self {
        Self {
            kind,
            key: None,
            layout: Layout::default(),
            style: Style::default(),
            children: Vec::new(),
            payload: None,
            accessibility: None,
        }
    }

    pub fn empty() -> Self {
        Self::new(BlockKind::Empty)
    }

    pub fn container(kind: BlockKind, children: impl IntoIterator<Item = Block>) -> Self {
        Self::new(kind).with_children(children)
    }

    pub fn kind(&self) -> BlockKind {
        self.kind
    }

    pub fn key(&self) -> Option<u64> {
        self.key
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn style(&self) -> &Style {
        &self.style
    }

    pub fn children(&self) -> &[Block] {
        &self.children
    }

    pub fn accessibility(&self) -> Option<&Accessibility> {
        self.accessibility.as_ref()
    }

    pub fn with_key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn with_layout(mut self, layout: Layout) -> Self {
        self.layout = layout;
        self
    }

    pub fn with_style(mut self, style: Style) -> Self {
        self.style = style;
        self
    }

    pub fn with_child(mut self, child: Block) -> Self {
        self.children.push(child);
        self
    }

    pub fn with_children(mut self, children: impl IntoIterator<Item = Block>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn with_accessibility(mut self, accessibility: Accessibility) -> Self {
        self.accessibility = Some(accessibility);
        self
    }

    pub fn with_payload<T>(mut self, payload: T) -> Self
    where
        T: Any + Send + Sync + 'static,
    {
        self.payload = Some(Arc::new(payload));
        self
    }

    pub fn payload<T>(&self) -> Option<&T>
    where
        T: Any + Send + Sync + 'static,
    {
        self.payload.as_deref()?.downcast_ref::<T>()
    }

    pub fn payload_arc<T>(&self) -> Option<Arc<T>>
    where
        T: Any + Send + Sync + 'static,
    {
        self.payload.as_ref()?.clone().downcast::<T>().ok()
    }
}

impl Default for Block {
    fn default() -> Self {
        Self::empty()
    }
}

impl fmt::Debug for Block {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Block")
            .field("kind", &self.kind)
            .field("key", &self.key)
            .field("layout", &self.layout)
            .field("style", &self.style)
            .field("children", &self.children)
            .field("has_payload", &self.payload.is_some())
            .field("accessibility", &self.accessibility)
            .finish()
    }
}
