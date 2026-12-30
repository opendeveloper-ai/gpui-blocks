use ui_core::{Block, BlockKind, Layout, LayoutDirection};
use ui_macro::widget;

struct Row;
struct RowBuilder {
    gap: f32,
    children: Vec<Block>,
}

impl Row {
    fn builder() -> RowBuilder {
        RowBuilder {
            gap: 0.0,
            children: Vec::new(),
        }
    }
}

impl RowBuilder {
    fn gap(mut self, value: f32) -> Self {
        self.gap = value;
        self
    }

    fn children(mut self, children: impl IntoIterator<Item = Block>) -> Self {
        self.children.extend(children);
        self
    }

    fn build(self) -> Block {
        Block::container(BlockKind::Row, self.children).with_layout(Layout {
            direction: LayoutDirection::Row,
            gap: self.gap,
            ..Layout::default()
        })
    }
}

struct Text;
struct TextBuilder {
    value: String,
}

impl Text {
    fn builder() -> TextBuilder {
        TextBuilder {
            value: String::new(),
        }
    }
}

impl TextBuilder {
    fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    fn build(self) -> Block {
        Block::new(BlockKind::Text).with_payload(self.value)
    }
}

struct Button;
struct ButtonBuilder {
    label: String,
}

impl Button {
    fn builder() -> ButtonBuilder {
        ButtonBuilder {
            label: String::new(),
        }
    }
}

impl ButtonBuilder {
    fn label(mut self, value: String) -> Self {
        self.label = value;
        self
    }

    fn on_press(self, _callback: impl Fn() + 'static) -> Self {
        self
    }

    fn build(self) -> Block {
        Block::new(BlockKind::Button).with_payload(self.label)
    }
}

#[widget]
fn sample_view() -> Block {
    Row {
        gap: 12.0,
        children: [
            Text { value: "hello" },
            Button {
                label: "Reset Camera",
                on_press: move || {},
            },
        ],
    }
}

#[test]
fn attribute_macro_generates_typed_nested_builder_calls() {
    let block = sample_view();

    assert_eq!(block.kind(), BlockKind::Row);
    assert_eq!(block.layout().gap, 12.0);
    assert_eq!(block.children().len(), 2);
    assert_eq!(
        block.children()[0].payload::<String>().map(String::as_str),
        Some("hello")
    );
    assert_eq!(
        block.children()[1].payload::<String>().map(String::as_str),
        Some("Reset Camera")
    );
}
