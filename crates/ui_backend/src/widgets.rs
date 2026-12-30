//! Renderer-independent block builders. This module is re-exported by the
//! `gpui-blocks` facade; it intentionally exposes no GPUI or wgpu types.

use std::fmt::{self, Debug};
use std::sync::Arc;

use crate::viewport_host::ViewportFrameStream;
use gpui_kit::{IntoElement, RenderOnce};
use ui_core::{
    Accessibility, AccessibilityRole, Action, Alignment, Block, BlockKind, Color, Dimension,
    EdgeInsets, GpuSignal, Justify, Layout, LayoutDirection, Signal, Style, Variant,
};
use ui_viewport3d::{
    SceneHandle, SceneHierarchyEntry, SceneNodeId, SceneSelection, ViewportInteractionHandle,
    ViewportPointerPosition,
};

/// Cloneable, type-erased value callback used by controlled input blocks.
pub struct ValueAction<T>(Arc<dyn Fn(T) + Send + Sync + 'static>);

impl<T> Clone for ValueAction<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> ValueAction<T> {
    pub fn new(callback: impl Fn(T) + Send + Sync + 'static) -> Self {
        Self(Arc::new(callback))
    }

    pub fn invoke(&self, value: T) {
        (self.0)(value);
    }
}

impl<T> fmt::Debug for ValueAction<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("ValueAction(..)")
    }
}

/// A text value that can either be static or bound to a normal UI Signal.
#[derive(Clone)]
pub enum TextContent {
    Static(Arc<str>),
    Signal(Arc<dyn TextSignalSource>),
}

impl TextContent {
    pub fn current(&self) -> Option<String> {
        match self {
            Self::Static(value) => Some(value.to_string()),
            Self::Signal(source) => source.current(),
        }
    }

    pub(crate) fn signal_source(&self) -> Option<Arc<dyn TextSignalSource>> {
        match self {
            Self::Static(_) => None,
            Self::Signal(source) => Some(Arc::clone(source)),
        }
    }
}

impl fmt::Debug for TextContent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static(value) => formatter.debug_tuple("Static").field(value).finish(),
            Self::Signal(_) => formatter.write_str("Signal(..)"),
        }
    }
}

/// Internal bridge for displaying a typed Signal as leaf text.
pub trait TextSignalSource: Send + Sync + 'static {
    fn current(&self) -> Option<String>;
    fn subscribe(
        &self,
        callback: Arc<dyn Fn(String) + Send + Sync + 'static>,
    ) -> Option<Box<dyn Send + Sync + 'static>>;
}

impl<T> TextSignalSource for Signal<T>
where
    T: Debug + Clone + Send + Sync + 'static,
{
    fn current(&self) -> Option<String> {
        (*self).try_get().map(|value| format!("{value:?}"))
    }

    fn subscribe(
        &self,
        callback: Arc<dyn Fn(String) + Send + Sync + 'static>,
    ) -> Option<Box<dyn Send + Sync + 'static>> {
        let subscription = (*self).subscribe(move |value| callback(format!("{value:?}")))?;
        Some(Box::new(subscription))
    }
}

/// Convert a static string-like or Signal value into Text content.
pub trait IntoTextContent {
    fn into_text_content(self) -> TextContent;
}

impl IntoTextContent for TextContent {
    fn into_text_content(self) -> TextContent {
        self
    }
}

impl IntoTextContent for String {
    fn into_text_content(self) -> TextContent {
        TextContent::Static(Arc::from(self))
    }
}

impl IntoTextContent for &str {
    fn into_text_content(self) -> TextContent {
        TextContent::Static(Arc::from(self))
    }
}

impl IntoTextContent for &String {
    fn into_text_content(self) -> TextContent {
        TextContent::Static(Arc::from(self.as_str()))
    }
}

macro_rules! impl_display_text {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl IntoTextContent for $ty {
                fn into_text_content(self) -> TextContent {
                    TextContent::Static(Arc::from(self.to_string()))
                }
            }
        )+
    };
}

impl_display_text!(
    bool, char, u8, u16, u32, u64, usize, i8, i16, i32, i64, isize, f32, f64
);

impl<T> IntoTextContent for Signal<T>
where
    T: Debug + Clone + Send + Sync + 'static,
{
    fn into_text_content(self) -> TextContent {
        TextContent::Signal(Arc::new(self))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TextProps {
    pub content: TextContent,
    pub color: Option<Color>,
    pub size: Option<f32>,
    pub weight: Option<f32>,
}

pub struct Text;

pub struct TextBuilder {
    content: Option<TextContent>,
    color: Option<Color>,
    size: Option<f32>,
    weight: Option<f32>,
    key: Option<u64>,
}

impl Text {
    pub fn builder() -> TextBuilder {
        TextBuilder {
            content: None,
            color: None,
            size: None,
            weight: None,
            key: None,
        }
    }
}

impl TextBuilder {
    pub fn value(mut self, value: impl IntoTextContent) -> Self {
        self.content = Some(value.into_text_content());
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.color = Some(color);
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = Some(size);
        self
    }

    pub fn weight(mut self, weight: f32) -> Self {
        self.weight = Some(weight);
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        let content = self
            .content
            .unwrap_or_else(|| TextContent::Static(Arc::from("")));
        Block::new(BlockKind::Text)
            .with_key_opt(self.key)
            .with_payload(TextProps {
                content,
                color: self.color,
                size: self.size,
                weight: self.weight,
            })
    }
}

// Keep `Block`'s stable public API small while allowing optional builder keys.
trait OptionalBlockKey {
    fn with_key_opt(self, key: Option<u64>) -> Self;
}

impl OptionalBlockKey for Block {
    fn with_key_opt(self, key: Option<u64>) -> Self {
        match key {
            Some(value) => self.with_key(value),
            None => self,
        }
    }
}

pub struct Row;
pub struct Column;
pub struct Stack;
pub struct Card;

pub struct ContainerBuilder {
    kind: BlockKind,
    children: Vec<Block>,
    layout: Layout,
    style: Style,
    key: Option<u64>,
}

impl ContainerBuilder {
    fn new(kind: BlockKind) -> Self {
        Self {
            kind,
            children: Vec::new(),
            layout: Layout::default(),
            style: Style::default(),
            key: None,
        }
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Block>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn child(mut self, child: Block) -> Self {
        self.children.push(child);
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.layout.gap = gap.max(0.0);
        self
    }

    pub fn padding(mut self, padding: impl IntoInsets) -> Self {
        self.layout.padding = padding.into_insets();
        self
    }

    pub fn margin(mut self, margin: impl IntoInsets) -> Self {
        self.layout.margin = margin.into_insets();
        self
    }

    pub fn width(mut self, width: impl IntoDimension) -> Self {
        self.layout.width = width.into_dimension();
        self
    }

    pub fn height(mut self, height: impl IntoDimension) -> Self {
        self.layout.height = height.into_dimension();
        self
    }

    pub fn min_width(mut self, value: f32) -> Self {
        self.layout.min_width = Some(value.max(0.0));
        self
    }

    pub fn max_width(mut self, value: f32) -> Self {
        self.layout.max_width = Some(value.max(0.0));
        self
    }

    pub fn min_height(mut self, value: f32) -> Self {
        self.layout.min_height = Some(value.max(0.0));
        self
    }

    pub fn max_height(mut self, value: f32) -> Self {
        self.layout.max_height = Some(value.max(0.0));
        self
    }

    pub fn align(mut self, align: Alignment) -> Self {
        self.layout.align = align;
        self
    }

    pub fn justify(mut self, justify: Justify) -> Self {
        self.layout.justify = justify;
        self
    }

    pub fn wrap(mut self, wrap: bool) -> Self {
        self.layout.wrap = wrap;
        self
    }

    pub fn background(mut self, color: Color) -> Self {
        self.style.background = Some(color);
        self
    }

    pub fn foreground(mut self, color: Color) -> Self {
        self.style.foreground = Some(color);
        self
    }

    pub fn border_color(mut self, color: Color) -> Self {
        self.style.border_color = Some(color);
        self
    }

    pub fn border_width(mut self, width: f32) -> Self {
        self.style.border_width = width.max(0.0);
        self
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.style.radius = radius.max(0.0);
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.style.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        let mut block = Block::container(self.kind, self.children)
            .with_layout(self.layout)
            .with_style(self.style);
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

impl Row {
    pub fn builder() -> ContainerBuilder {
        let mut builder = ContainerBuilder::new(BlockKind::Row);
        builder.layout.direction = LayoutDirection::Row;
        builder
    }
}

impl Column {
    pub fn builder() -> ContainerBuilder {
        ContainerBuilder::new(BlockKind::Column)
    }
}

impl Stack {
    pub fn builder() -> ContainerBuilder {
        let mut builder = ContainerBuilder::new(BlockKind::Stack);
        builder.layout.direction = LayoutDirection::Stack;
        builder
    }
}

impl Card {
    pub fn builder() -> ContainerBuilder {
        ContainerBuilder::new(BlockKind::Card)
    }
}

pub trait IntoInsets {
    fn into_insets(self) -> EdgeInsets;
}

impl IntoInsets for f32 {
    fn into_insets(self) -> EdgeInsets {
        EdgeInsets::all(self)
    }
}

impl IntoInsets for EdgeInsets {
    fn into_insets(self) -> EdgeInsets {
        self
    }
}

pub trait IntoDimension {
    fn into_dimension(self) -> Dimension;
}

impl IntoDimension for f32 {
    fn into_dimension(self) -> Dimension {
        Dimension::Px(self)
    }
}

impl IntoDimension for Dimension {
    fn into_dimension(self) -> Dimension {
        self
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ButtonProps {
    pub label: String,
    pub variant: Variant,
    pub disabled: bool,
    pub on_press: Option<Action>,
}

pub struct Button;

pub struct ButtonBuilder {
    label: String,
    variant: Variant,
    disabled: bool,
    on_press: Option<Action>,
    key: Option<u64>,
}

impl Button {
    pub fn builder() -> ButtonBuilder {
        ButtonBuilder {
            label: String::new(),
            variant: Variant::Primary,
            disabled: false,
            on_press: None,
            key: None,
        }
    }
}

impl ButtonBuilder {
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_press(mut self, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_press = Some(Action::new(callback));
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        Block::new(BlockKind::Button)
            .with_key_opt(self.key)
            .with_payload(ButtonProps {
                label: self.label,
                variant: self.variant,
                disabled: self.disabled,
                on_press: self.on_press,
            })
    }
}

#[derive(Clone)]
#[doc(hidden)]
pub enum InputValue {
    Static(String),
    Signal(Signal<String>),
}

pub trait IntoInputValue {
    fn into_input_value(self) -> InputValue;
}

impl IntoInputValue for String {
    fn into_input_value(self) -> InputValue {
        InputValue::Static(self)
    }
}

impl IntoInputValue for &str {
    fn into_input_value(self) -> InputValue {
        InputValue::Static(self.to_owned())
    }
}

impl IntoInputValue for Signal<String> {
    fn into_input_value(self) -> InputValue {
        InputValue::Signal(self)
    }
}

impl InputValue {
    pub(crate) fn current(&self) -> String {
        match self {
            Self::Static(value) => value.clone(),
            Self::Signal(signal) => signal.try_get().unwrap_or_default(),
        }
    }

    pub(crate) fn update(&self, value: String) {
        if let Self::Signal(signal) = self {
            signal.set_if_alive(value);
        }
    }

    pub(crate) fn subscribe(
        &self,
        callback: impl Fn(String) + Send + Sync + 'static,
    ) -> Option<Box<dyn Send + Sync + 'static>> {
        match self {
            Self::Static(_) => None,
            Self::Signal(signal) => (*signal)
                .subscribe(callback)
                .map(|subscription| Box::new(subscription) as Box<dyn Send + Sync>),
        }
    }
}

impl fmt::Debug for InputValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static(value) => formatter.debug_tuple("Static").field(value).finish(),
            Self::Signal(_) => formatter.write_str("Signal(..)"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct InputProps {
    pub value: InputValue,
    pub placeholder: String,
    pub disabled: bool,
    pub on_change: Option<ValueAction<String>>,
}

pub struct Input;
pub struct InputBuilder {
    value: InputValue,
    placeholder: String,
    disabled: bool,
    on_change: Option<ValueAction<String>>,
    key: Option<u64>,
}

impl Input {
    pub fn builder() -> InputBuilder {
        InputBuilder {
            value: InputValue::Static(String::new()),
            placeholder: String::new(),
            disabled: false,
            on_change: None,
            key: None,
        }
    }
}

impl InputBuilder {
    pub fn value(mut self, value: impl IntoInputValue) -> Self {
        self.value = value.into_input_value();
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, callback: impl Fn(String) + Send + Sync + 'static) -> Self {
        self.on_change = Some(ValueAction::new(callback));
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        Block::new(BlockKind::Input)
            .with_key_opt(self.key)
            .with_payload(InputProps {
                value: self.value,
                placeholder: self.placeholder,
                disabled: self.disabled,
                on_change: self.on_change,
            })
    }
}

#[derive(Clone)]
#[doc(hidden)]
pub enum ToggleValue {
    Static(bool),
    Signal(Signal<bool>),
}

pub trait IntoToggleValue {
    fn into_toggle_value(self) -> ToggleValue;
}

impl IntoToggleValue for bool {
    fn into_toggle_value(self) -> ToggleValue {
        ToggleValue::Static(self)
    }
}

impl IntoToggleValue for Signal<bool> {
    fn into_toggle_value(self) -> ToggleValue {
        ToggleValue::Signal(self)
    }
}

impl ToggleValue {
    pub(crate) fn current(&self) -> bool {
        match self {
            Self::Static(value) => *value,
            Self::Signal(signal) => signal.try_get().unwrap_or(false),
        }
    }

    pub(crate) fn update(&self, value: bool) -> bool {
        match self {
            Self::Static(_) => false,
            Self::Signal(signal) => signal.set_if_alive(value),
        }
    }

    pub(crate) fn subscribe(
        &self,
        callback: impl Fn(bool) + Send + Sync + 'static,
    ) -> Option<Box<dyn Send + Sync + 'static>> {
        match self {
            Self::Static(_) => None,
            Self::Signal(signal) => (*signal)
                .subscribe(callback)
                .map(|subscription| Box::new(subscription) as Box<dyn Send + Sync>),
        }
    }
}

impl fmt::Debug for ToggleValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static(value) => formatter.debug_tuple("Static").field(value).finish(),
            Self::Signal(_) => formatter.write_str("Signal(..)"),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ToggleProps {
    pub value: ToggleValue,
    pub disabled: bool,
    pub on_change: Option<ValueAction<bool>>,
}

pub struct Toggle;
pub struct ToggleBuilder {
    value: ToggleValue,
    disabled: bool,
    on_change: Option<ValueAction<bool>>,
    key: Option<u64>,
}

impl Toggle {
    pub fn builder() -> ToggleBuilder {
        ToggleBuilder {
            value: ToggleValue::Static(false),
            disabled: false,
            on_change: None,
            key: None,
        }
    }
}

impl ToggleBuilder {
    pub fn value(mut self, value: impl IntoToggleValue) -> Self {
        self.value = value.into_toggle_value();
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, callback: impl Fn(bool) + Send + Sync + 'static) -> Self {
        self.on_change = Some(ValueAction::new(callback));
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        let mut block = Block::new(BlockKind::Toggle).with_payload(ToggleProps {
            value: self.value,
            disabled: self.disabled,
            on_change: self.on_change,
        });
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

#[derive(Clone, Copy, Debug)]
#[doc(hidden)]
pub enum SliderModel {
    Static(f32),
    Signal(Signal<f32>),
    GpuSignal(GpuSignal<f32>),
}

pub trait IntoSliderModel {
    fn into_slider_model(self) -> SliderModel;
}

impl IntoSliderModel for f32 {
    fn into_slider_model(self) -> SliderModel {
        SliderModel::Static(self)
    }
}

impl IntoSliderModel for Signal<f32> {
    fn into_slider_model(self) -> SliderModel {
        SliderModel::Signal(self)
    }
}

impl IntoSliderModel for GpuSignal<f32> {
    fn into_slider_model(self) -> SliderModel {
        SliderModel::GpuSignal(self)
    }
}

impl SliderModel {
    pub(crate) fn current(self) -> f32 {
        match self {
            Self::Static(value) => value,
            Self::Signal(signal) => signal.try_get().unwrap_or(0.0),
            Self::GpuSignal(signal) => signal.try_get().unwrap_or(0.0),
        }
    }

    pub(crate) fn update(self, value: f32) {
        match self {
            Self::Static(_) => {}
            Self::Signal(signal) => {
                signal.set_if_alive(value);
            }
            Self::GpuSignal(signal) => {
                signal.set_if_alive(value);
            }
        }
    }

    pub(crate) fn subscribe(
        self,
        callback: impl Fn(f32) + Send + Sync + 'static,
    ) -> Option<Box<dyn Send + Sync + 'static>> {
        match self {
            Self::Static(_) => None,
            Self::Signal(signal) => signal
                .subscribe(callback)
                .map(|subscription| Box::new(subscription) as Box<dyn Send + Sync>),
            Self::GpuSignal(signal) => signal
                .subscribe(callback)
                .map(|subscription| Box::new(subscription) as Box<dyn Send + Sync>),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SliderProps {
    pub value: SliderModel,
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub disabled: bool,
    pub on_change: Option<ValueAction<f32>>,
}

pub struct Slider;
pub struct SliderBuilder {
    value: SliderModel,
    min: f32,
    max: f32,
    step: f32,
    disabled: bool,
    on_change: Option<ValueAction<f32>>,
    key: Option<u64>,
}

impl Slider {
    pub fn builder() -> SliderBuilder {
        SliderBuilder {
            value: SliderModel::Static(0.0),
            min: 0.0,
            max: 1.0,
            step: 0.01,
            disabled: false,
            on_change: None,
            key: None,
        }
    }
}

impl SliderBuilder {
    pub fn value(mut self, value: impl IntoSliderModel) -> Self {
        self.value = value.into_slider_model();
        self
    }

    pub fn min(mut self, min: f32) -> Self {
        self.min = min;
        self
    }

    pub fn max(mut self, max: f32) -> Self {
        self.max = max;
        self
    }

    pub fn step(mut self, step: f32) -> Self {
        self.step = step.max(f32::EPSILON);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn on_change(mut self, callback: impl Fn(f32) + Send + Sync + 'static) -> Self {
        self.on_change = Some(ValueAction::new(callback));
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        let mut block = Block::new(BlockKind::Slider).with_payload(SliderProps {
            value: self.value,
            min: self.min.min(self.max),
            max: self.max.max(self.min),
            step: self.step,
            disabled: self.disabled,
            on_change: self.on_change,
        });
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

#[derive(Clone, Debug)]
pub(crate) struct SelectProps {
    pub options: Vec<String>,
    pub selected: Option<usize>,
    pub on_change: Option<ValueAction<usize>>,
    pub placeholder: String,
    pub disabled: bool,
}

pub struct Select;
pub struct SelectBuilder {
    options: Vec<String>,
    selected: Option<usize>,
    on_change: Option<ValueAction<usize>>,
    placeholder: String,
    disabled: bool,
    key: Option<u64>,
}

impl Select {
    pub fn builder() -> SelectBuilder {
        SelectBuilder {
            options: Vec::new(),
            selected: None,
            on_change: None,
            placeholder: String::new(),
            disabled: false,
            key: None,
        }
    }
}

impl SelectBuilder {
    pub fn options<I, S>(mut self, options: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.options = options.into_iter().map(Into::into).collect();
        self
    }

    pub fn value(mut self, selected: usize) -> Self {
        self.selected = Some(selected);
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn on_change(mut self, callback: impl Fn(usize) + Send + Sync + 'static) -> Self {
        self.on_change = Some(ValueAction::new(callback));
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        let mut block = Block::new(BlockKind::Select).with_payload(SelectProps {
            options: self.options,
            selected: self.selected,
            on_change: self.on_change,
            placeholder: self.placeholder,
            disabled: self.disabled,
        });
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ModalProps {
    pub open: bool,
    pub title: String,
    pub on_close: Option<Action>,
}

pub struct Modal;
pub struct ModalBuilder {
    open: bool,
    title: String,
    children: Vec<Block>,
    on_close: Option<Action>,
    key: Option<u64>,
}

impl Modal {
    pub fn builder() -> ModalBuilder {
        ModalBuilder {
            open: false,
            title: String::new(),
            children: Vec::new(),
            on_close: None,
            key: None,
        }
    }
}

impl ModalBuilder {
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Block>) -> Self {
        self.children.extend(children);
        self
    }

    pub fn on_close(mut self, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_close = Some(Action::new(callback));
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        let mut block =
            Block::container(BlockKind::Modal, self.children).with_payload(ModalProps {
                open: self.open,
                title: self.title,
                on_close: self.on_close,
            });
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Viewport3DProps {
    pub scene: SceneHandle,
    pub instance_scale: Option<GpuSignal<f32>>,
    pub frame_stream: Option<ViewportFrameStream>,
    pub interaction: Option<ViewportInteractionHandle>,
    pub on_pick_request: Option<ValueAction<ViewportPointerPosition>>,
    pub on_camera_change: Option<ValueAction<ui_viewport3d::Camera>>,
    pub width: f32,
    pub height: f32,
}

pub struct Viewport3D;
pub struct Viewport3DBuilder {
    scene: SceneHandle,
    instance_scale: Option<GpuSignal<f32>>,
    frame_stream: Option<ViewportFrameStream>,
    interaction: Option<ViewportInteractionHandle>,
    on_pick_request: Option<ValueAction<ViewportPointerPosition>>,
    on_camera_change: Option<ValueAction<ui_viewport3d::Camera>>,
    width: f32,
    height: f32,
    key: Option<u64>,
}

impl Viewport3D {
    pub fn builder() -> Viewport3DBuilder {
        Viewport3DBuilder {
            scene: SceneHandle::default(),
            instance_scale: None,
            frame_stream: None,
            interaction: None,
            on_pick_request: None,
            on_camera_change: None,
            width: 640.0,
            height: 420.0,
            key: None,
        }
    }
}

impl Viewport3DBuilder {
    pub fn scene(mut self, scene: SceneHandle) -> Self {
        self.scene = scene;
        self
    }

    pub fn instance_scale(mut self, scale: GpuSignal<f32>) -> Self {
        self.instance_scale = Some(scale);
        self
    }

    /// Attach a latest-frame stream. Published readback frames are presented
    /// through GPUI's normal image compositor.
    pub fn frame_stream(mut self, stream: ViewportFrameStream) -> Self {
        self.frame_stream = Some(stream);
        self
    }

    /// Attach shared camera and pointer-interaction state. Middle drag orbits,
    /// right drag pans, and the wheel zooms the camera.
    pub fn interaction(mut self, interaction: ViewportInteractionHandle) -> Self {
        self.interaction = Some(interaction);
        self
    }

    /// Receive a short left-click pick request in GPUI window coordinates.
    /// Convert the point to viewport-local pixels before calling
    /// `Scene::pick_viewport`.
    pub fn on_pick_request(
        mut self,
        callback: impl Fn(ViewportPointerPosition) + Send + Sync + 'static,
    ) -> Self {
        self.on_pick_request = Some(ValueAction::new(callback));
        self
    }

    /// Receive camera snapshots after pointer navigation. Use this to schedule
    /// the next WGPU scene frame with the updated camera.
    pub fn on_camera_change(
        mut self,
        callback: impl Fn(ui_viewport3d::Camera) + Send + Sync + 'static,
    ) -> Self {
        self.on_camera_change = Some(ValueAction::new(callback));
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(1.0);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(1.0);
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        let mut block = Block::new(BlockKind::Viewport3D).with_payload(Viewport3DProps {
            scene: self.scene,
            instance_scale: self.instance_scale,
            frame_stream: self.frame_stream,
            interaction: self.interaction,
            on_pick_request: self.on_pick_request,
            on_camera_change: self.on_camera_change,
            width: self.width,
            height: self.height,
        });
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

/// Type-erased custom widget payload.
///
/// `widget()` accepts cloneable, thread-safe `RenderOnce` values. `factory()`
/// is the general escape hatch: it stores a thread-safe factory and constructs
/// the actual GPUI Kit component on the UI thread during rendering. The
/// component itself therefore does not need to be `Send` or `Sync`.
pub struct CustomWidgetPayload {
    render: Arc<dyn CustomRender>,
}

impl Clone for CustomWidgetPayload {
    fn clone(&self) -> Self {
        Self {
            render: Arc::clone(&self.render),
        }
    }
}

trait CustomRender: Send + Sync {
    fn render(&self, window: &mut gpui_kit::Window, cx: &mut gpui_kit::App)
    -> gpui_kit::AnyElement;
}

struct CloneWidget<T>(T);

impl<T> CustomRender for CloneWidget<T>
where
    T: RenderOnce + Clone + Send + Sync + 'static,
{
    fn render(
        &self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) -> gpui_kit::AnyElement {
        self.0.clone().render(window, cx).into_any_element()
    }
}

struct WidgetFactory<F, W> {
    factory: F,
    marker: std::marker::PhantomData<fn() -> W>,
}

impl<F, W> CustomRender for WidgetFactory<F, W>
where
    F: Fn() -> W + Send + Sync + 'static,
    W: RenderOnce + 'static,
{
    fn render(
        &self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) -> gpui_kit::AnyElement {
        (self.factory)().render(window, cx).into_any_element()
    }
}

impl CustomWidgetPayload {
    fn new<T>(widget: T) -> Self
    where
        T: RenderOnce + Clone + Send + Sync + 'static,
    {
        Self {
            render: Arc::new(CloneWidget(widget)),
        }
    }

    fn from_factory<F, W>(factory: F) -> Self
    where
        F: Fn() -> W + Send + Sync + 'static,
        W: RenderOnce + 'static,
    {
        Self {
            render: Arc::new(WidgetFactory {
                factory,
                marker: std::marker::PhantomData,
            }),
        }
    }

    pub(crate) fn render(
        &self,
        window: &mut gpui_kit::Window,
        cx: &mut gpui_kit::App,
    ) -> gpui_kit::AnyElement {
        self.render.render(window, cx)
    }
}

/// Trait implemented for cloneable GPUI Kit `RenderOnce` values.
///
/// For non-`Send`/non-`Sync` component values, prefer `CustomBuilder::factory`.
pub trait IntoCustomWidget: Sized {
    fn into_custom_widget(self) -> CustomWidgetPayload;
}

impl<T> IntoCustomWidget for T
where
    T: RenderOnce + Clone + Send + Sync + 'static,
{
    fn into_custom_widget(self) -> CustomWidgetPayload {
        CustomWidgetPayload::new(self)
    }
}

pub(crate) struct CustomProps {
    pub widget: CustomWidgetPayload,
}

pub struct Custom;
pub struct CustomBuilder {
    widget: Option<CustomWidgetPayload>,
    key: Option<u64>,
}

impl Custom {
    pub fn builder() -> CustomBuilder {
        CustomBuilder {
            widget: None,
            key: None,
        }
    }
}

impl CustomBuilder {
    pub fn widget(mut self, widget: impl IntoCustomWidget) -> Self {
        self.widget = Some(widget.into_custom_widget());
        self
    }

    pub fn props(self, widget: impl IntoCustomWidget) -> Self {
        self.widget(widget)
    }

    /// Build a Kit component at render time. `W` may contain non-thread-safe
    /// GPUI internals because only the factory is retained in the Block tree.
    pub fn factory<F, W>(mut self, factory: F) -> Self
    where
        F: Fn() -> W + Send + Sync + 'static,
        W: RenderOnce + 'static,
    {
        self.widget = Some(CustomWidgetPayload::from_factory(factory));
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    pub fn build(self) -> Block {
        let mut block = Block::new(BlockKind::Custom).with_payload(CustomProps {
            widget: self
                .widget
                .expect("Custom requires `widget`, `props`, or `factory`"),
        });
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

// -------------------------------------------------------------------------
// Tier 2 composed recipes. Recipes compile to ordinary Tier 1 Block trees.
// -------------------------------------------------------------------------

pub struct InspectorPanel;
pub struct InspectorPanelBuilder {
    title: String,
    children: Vec<Block>,
    width: Option<f32>,
    key: Option<u64>,
}

impl InspectorPanel {
    pub fn builder() -> InspectorPanelBuilder {
        InspectorPanelBuilder {
            title: String::new(),
            children: Vec::new(),
            width: None,
            key: None,
        }
    }
}

impl InspectorPanelBuilder {
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }
    pub fn children(mut self, children: impl IntoIterator<Item = Block>) -> Self {
        self.children.extend(children);
        self
    }
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }
    pub fn build(self) -> Block {
        let mut column = Column::builder()
            .gap(8.0)
            .padding(12.0)
            .children(
                std::iter::once(Text::builder().value(self.title).size(16.0).build())
                    .chain(self.children),
            )
            .build();
        if let Some(width) = self.width {
            column = Block::container(BlockKind::Card, [column]).with_layout(Layout {
                width: Dimension::Px(width),
                ..Layout::default()
            });
        }
        if let Some(key) = self.key {
            column = column.with_key(key);
        }
        column
    }
}

pub struct Toolbar;
pub struct ToolbarBuilder {
    title: String,
    children: Vec<Block>,
    gap: f32,
    key: Option<u64>,
}

impl Toolbar {
    pub fn builder() -> ToolbarBuilder {
        ToolbarBuilder {
            title: String::new(),
            children: Vec::new(),
            gap: 8.0,
            key: None,
        }
    }
}

impl ToolbarBuilder {
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }
    pub fn children(mut self, children: impl IntoIterator<Item = Block>) -> Self {
        self.children.extend(children);
        self
    }
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap;
        self
    }
    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }
    pub fn build(self) -> Block {
        let mut children = Vec::new();
        if !self.title.is_empty() {
            children.push(Text::builder().value(self.title).build());
        }
        children.extend(self.children);
        let mut block = Row::builder()
            .gap(self.gap)
            .padding(8.0)
            .children(children)
            .build();
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

pub struct SplitWorkspace;
pub struct SplitWorkspaceBuilder {
    left: Option<Block>,
    right: Option<Block>,
    ratio: f32,
    key: Option<u64>,
}

impl SplitWorkspace {
    pub fn builder() -> SplitWorkspaceBuilder {
        SplitWorkspaceBuilder {
            left: None,
            right: None,
            ratio: 0.5,
            key: None,
        }
    }
}

impl SplitWorkspaceBuilder {
    pub fn left(mut self, left: Block) -> Self {
        self.left = Some(left);
        self
    }
    pub fn right(mut self, right: Block) -> Self {
        self.right = Some(right);
        self
    }
    pub fn ratio(mut self, ratio: f32) -> Self {
        self.ratio = ratio.clamp(0.05, 0.95);
        self
    }
    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }
    pub fn build(self) -> Block {
        let left = self.left.unwrap_or_else(Block::empty);
        let right = self.right.unwrap_or_else(Block::empty);
        let first = Block::container(BlockKind::Column, [left]).with_layout(Layout {
            width: Dimension::Percent(self.ratio * 100.0),
            ..Layout::default()
        });
        let second = Block::container(BlockKind::Column, [right]).with_layout(Layout {
            width: Dimension::Percent((1.0 - self.ratio) * 100.0),
            ..Layout::default()
        });
        let mut block = Row::builder().children([first, second]).build();
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

/// Payload for a signal-backed page navigation block.
#[derive(Clone, Debug)]
pub(crate) struct NavigationProps {
    pub selected: Signal<usize>,
    pub labels: Vec<String>,
    pub sidebar_width: f32,
    pub gap: f32,
}

/// A vertical page navigator that renders only the currently selected page.
///
/// The selected page is controlled by a normal [`Signal<usize>`]. Keep the
/// corresponding `ui_core::SignalLease` alive for as long as the navigation is mounted.
pub struct Navigation;

pub struct NavigationBuilder {
    selected: Option<Signal<usize>>,
    pages: Vec<(String, Block)>,
    sidebar_width: f32,
    gap: f32,
    key: Option<u64>,
}

impl Navigation {
    pub fn builder() -> NavigationBuilder {
        NavigationBuilder {
            selected: None,
            pages: Vec::new(),
            sidebar_width: 184.0,
            gap: 14.0,
            key: None,
        }
    }
}

impl NavigationBuilder {
    /// Bind the currently selected page index. This signal is required.
    pub fn selected(mut self, selected: Signal<usize>) -> Self {
        self.selected = Some(selected);
        self
    }

    /// Add a page in navigation order.
    pub fn page(mut self, label: impl Into<String>, content: Block) -> Self {
        self.pages.push((label.into(), content));
        self
    }

    /// Set the fixed width of the navigation rail in logical pixels.
    pub fn sidebar_width(mut self, width: f32) -> Self {
        self.sidebar_width = width.max(120.0);
        self
    }

    /// Set the horizontal gap between the navigation rail and page content.
    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap.max(0.0);
        self
    }

    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }

    /// Build the navigation block. Call [`NavigationBuilder::selected`] first.
    ///
    /// # Panics
    ///
    /// Panics when no selected-page signal has been provided.
    pub fn build(self) -> Block {
        let selected = self
            .selected
            .expect("NavigationBuilder requires a selected-page Signal");
        let labels = self.pages.iter().map(|(label, _)| label.clone()).collect();
        let children = self
            .pages
            .into_iter()
            .map(|(_, page)| page)
            .collect::<Vec<_>>();
        let mut block =
            Block::container(BlockKind::Navigation, children).with_payload(NavigationProps {
                selected,
                labels,
                sidebar_width: self.sidebar_width,
                gap: self.gap,
            });
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

pub struct SceneHierarchy;
pub struct SceneHierarchyBuilder {
    scene: SceneHandle,
    selected: Option<Signal<Option<u32>>>,
    on_select: Option<ValueAction<u32>>,
    entries: Vec<SceneHierarchyEntry>,
    selection: Option<SceneSelection>,
    on_select_node: Option<ValueAction<SceneNodeId>>,
    indent_step: f32,
    key: Option<u64>,
}

impl SceneHierarchy {
    pub fn builder() -> SceneHierarchyBuilder {
        SceneHierarchyBuilder {
            scene: SceneHandle::default(),
            selected: None,
            on_select: None,
            entries: Vec::new(),
            selection: None,
            on_select_node: None,
            indent_step: 14.0,
            key: None,
        }
    }
}

impl SceneHierarchyBuilder {
    pub fn scene(mut self, scene: SceneHandle) -> Self {
        self.scene = scene;
        self
    }
    /// Legacy integer selection signal retained for source compatibility.
    pub fn selected(mut self, selected: Signal<Option<u32>>) -> Self {
        self.selected = Some(selected);
        self
    }
    /// Legacy integer selection callback retained for source compatibility.
    pub fn on_select(mut self, callback: impl Fn(u32) + Send + Sync + 'static) -> Self {
        self.on_select = Some(ValueAction::new(callback));
        self
    }
    /// Provide the latest flattened scene hierarchy snapshot. Rebuild the
    /// block after scene revisions to refresh names, nesting, and visibility.
    pub fn entries(mut self, entries: impl IntoIterator<Item = SceneHierarchyEntry>) -> Self {
        self.entries = entries.into_iter().collect();
        self
    }
    /// Share stable node selection state with the viewport and editor.
    pub fn selection(mut self, selection: SceneSelection) -> Self {
        self.selection = Some(selection);
        self
    }
    /// Called with the stable node ID when a hierarchy row is selected.
    /// Update the shared selection against the latest Scene in this callback.
    pub fn on_select_node(
        mut self,
        callback: impl Fn(SceneNodeId) + Send + Sync + 'static,
    ) -> Self {
        self.on_select_node = Some(ValueAction::new(callback));
        self
    }
    /// Set the indentation step in logical pixels for each hierarchy depth.
    pub fn indent_step(mut self, indent_step: f32) -> Self {
        if indent_step.is_finite() && indent_step >= 0.0 {
            self.indent_step = indent_step.min(96.0);
        }
        self
    }
    pub fn key(mut self, key: u64) -> Self {
        self.key = Some(key);
        self
    }
    pub fn build(self) -> Block {
        let legacy_selected = self.selected.and_then(|signal| signal.try_get());
        let selected_node = self
            .selection
            .as_ref()
            .and_then(|selection| selection.selected().ok().flatten());
        let mut children = vec![
            Text::builder()
                .value(format!("Scene {}", self.scene.id()))
                .build(),
        ];

        if let Some(selected) = legacy_selected {
            children.push(
                Text::builder()
                    .value(format!("Selected: {selected:?}"))
                    .build(),
            );
            if let (Some(selected_id), Some(on_select)) = (selected, self.on_select.clone()) {
                children.push(
                    Button::builder()
                        .label("Select current")
                        .on_press(move || on_select.invoke(selected_id))
                        .build(),
                );
            }
        }

        if self.entries.is_empty() {
            children.push(Text::builder().value("No scene objects").build());
        } else {
            let entries: Arc<[SceneHierarchyEntry]> = self.entries.into();
            for entry in entries.iter() {
                let is_selected = selected_node == Some(entry.id);
                let indent_units = ((entry.depth.min(32) as f32 * self.indent_step / 4.0).round()
                    as usize)
                    .min(48);
                let indent = " ".repeat(indent_units * 2);
                let disclosure = if entry.child_count > 0 { "▾ " } else { "  " };
                let visibility = if entry.visible { "● " } else { "○ " };
                let geometry = if entry.has_mesh { " [mesh]" } else { "" };
                let label = format!("{indent}{disclosure}{visibility}{}{geometry}", entry.name);
                let mut row = Button::builder().label(label).variant(if is_selected {
                    Variant::Primary
                } else {
                    Variant::Secondary
                });
                if self.selection.is_some() || self.on_select_node.is_some() {
                    let node_id = entry.id;
                    let selection = self.selection.clone();
                    let snapshot = Arc::clone(&entries);
                    let on_select_node = self.on_select_node.clone();
                    row = row.on_press(move || {
                        if let Some(selection) = selection.as_ref() {
                            let _ = selection.select_from_hierarchy(&snapshot, Some(node_id));
                        }
                        if let Some(callback) = on_select_node.as_ref() {
                            callback.invoke(node_id);
                        }
                    });
                }
                children.push(row.build());
            }
        }

        let mut block = Column::builder()
            .gap(4.0)
            .padding(8.0)
            .children(children)
            .build();
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

// ---------------------------------------------------------------------------
// Phase 11: composable component families and accessible semantics.
// These builders assemble the existing renderer-neutral Block vocabulary;
// only Tabs needs a dedicated renderer node to retain signal-driven selection.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeTone {
    #[default]
    Neutral,
    Info,
    Success,
    Warning,
    Danger,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BadgeSize {
    Small,
    #[default]
    Medium,
    Large,
}

pub struct Badge;
pub struct BadgeBuilder {
    label: String,
    tone: BadgeTone,
    size: BadgeSize,
    key: Option<u64>,
}
impl Badge {
    pub fn builder() -> BadgeBuilder {
        BadgeBuilder {
            label: String::new(),
            tone: BadgeTone::Neutral,
            size: BadgeSize::Medium,
            key: None,
        }
    }
}
impl BadgeBuilder {
    pub fn label(mut self, value: impl Into<String>) -> Self {
        self.label = value.into();
        self
    }
    pub fn tone(mut self, value: BadgeTone) -> Self {
        self.tone = value;
        self
    }
    pub fn size(mut self, value: BadgeSize) -> Self {
        self.size = value;
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let (bg, fg, pad, font) = match self.tone {
            BadgeTone::Neutral => (Color::rgb(55, 65, 81), Color::rgb(229, 231, 235), 8.0, 11.0),
            BadgeTone::Info => (
                Color::rgb(30, 64, 100),
                Color::rgb(191, 219, 254),
                8.0,
                11.0,
            ),
            BadgeTone::Success => (Color::rgb(22, 76, 57), Color::rgb(187, 247, 208), 8.0, 11.0),
            BadgeTone::Warning => (Color::rgb(92, 63, 18), Color::rgb(253, 230, 138), 8.0, 11.0),
            BadgeTone::Danger => (
                Color::rgb(105, 36, 47),
                Color::rgb(254, 202, 202),
                8.0,
                11.0,
            ),
        };
        let (padding, radius, text_size) = match self.size {
            BadgeSize::Small => (4.0, 6.0, 10.0),
            BadgeSize::Medium => (pad, 8.0, font),
            BadgeSize::Large => (10.0, 9.0, 12.0),
        };
        let mut block = Card::builder()
            .padding(padding)
            .radius(radius)
            .background(bg)
            .children([Text::builder()
                .value(self.label.clone())
                .color(fg)
                .size(text_size)
                .weight(600.0)
                .build()])
            .build()
            .with_accessibility(Accessibility::new(AccessibilityRole::Status).label(self.label));
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AlertTone {
    Info,
    #[default]
    Neutral,
    Success,
    Warning,
    Danger,
}

pub struct Alert;
pub struct AlertBuilder {
    title: String,
    message: String,
    tone: AlertTone,
    dismissible: bool,
    on_dismiss: Option<Action>,
    key: Option<u64>,
}
impl Alert {
    pub fn builder() -> AlertBuilder {
        AlertBuilder {
            title: String::new(),
            message: String::new(),
            tone: AlertTone::Neutral,
            dismissible: false,
            on_dismiss: None,
            key: None,
        }
    }
}
impl AlertBuilder {
    pub fn title(mut self, value: impl Into<String>) -> Self {
        self.title = value.into();
        self
    }
    pub fn message(mut self, value: impl Into<String>) -> Self {
        self.message = value.into();
        self
    }
    pub fn tone(mut self, value: AlertTone) -> Self {
        self.tone = value;
        self
    }
    pub fn dismissible(mut self, value: bool) -> Self {
        self.dismissible = value;
        self
    }
    pub fn on_dismiss(mut self, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_dismiss = Some(Action::new(callback));
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let (background, border, foreground, role) = match self.tone {
            AlertTone::Neutral => (
                Color::rgb(35, 40, 49),
                Color::rgb(75, 85, 99),
                Color::rgb(229, 231, 235),
                AccessibilityRole::Status,
            ),
            AlertTone::Info => (
                Color::rgb(18, 42, 67),
                Color::rgb(59, 130, 246),
                Color::rgb(219, 234, 254),
                AccessibilityRole::Status,
            ),
            AlertTone::Success => (
                Color::rgb(18, 54, 43),
                Color::rgb(34, 197, 94),
                Color::rgb(220, 252, 231),
                AccessibilityRole::Status,
            ),
            AlertTone::Warning => (
                Color::rgb(67, 48, 17),
                Color::rgb(234, 179, 8),
                Color::rgb(254, 243, 199),
                AccessibilityRole::Alert,
            ),
            AlertTone::Danger => (
                Color::rgb(68, 28, 37),
                Color::rgb(239, 68, 68),
                Color::rgb(254, 226, 226),
                AccessibilityRole::Alert,
            ),
        };
        let mut body = vec![
            Text::builder()
                .value(self.title.clone())
                .size(13.0)
                .weight(700.0)
                .color(foreground)
                .build(),
            Text::builder()
                .value(self.message)
                .size(12.0)
                .color(foreground)
                .build(),
        ];
        if self.dismissible
            && let Some(action) = self.on_dismiss
        {
            body.push(
                Button::builder()
                    .label("Dismiss")
                    .variant(Variant::Ghost)
                    .on_press(move || action.invoke())
                    .build(),
            );
        }
        let mut block = Card::builder()
            .gap(6.0)
            .padding(12.0)
            .background(background)
            .border_color(border)
            .border_width(1.0)
            .radius(8.0)
            .children(body)
            .build()
            .with_accessibility(Accessibility::new(role).label(self.title));
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

pub struct Progress;
pub struct ProgressBuilder {
    label: String,
    value: Option<f32>,
    show_value: bool,
    key: Option<u64>,
}
impl Progress {
    pub fn builder() -> ProgressBuilder {
        ProgressBuilder {
            label: String::new(),
            value: None,
            show_value: false,
            key: None,
        }
    }
}
impl ProgressBuilder {
    pub fn label(mut self, value: impl Into<String>) -> Self {
        self.label = value.into();
        self
    }
    /// Set a determinate percentage in the inclusive range 0–100. Omit for an indeterminate track.
    pub fn value(mut self, value: f32) -> Self {
        self.value = Some(if value.is_finite() {
            value.clamp(0.0, 100.0)
        } else {
            0.0
        });
        self
    }
    pub fn indeterminate(mut self) -> Self {
        self.value = None;
        self
    }
    pub fn show_value(mut self, value: bool) -> Self {
        self.show_value = value;
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let percentage = self.value.unwrap_or(36.0);
        let track = Stack::builder()
            .width(Dimension::Fill)
            .height(8.0)
            .background(Color::rgb(55, 65, 81))
            .radius(4.0)
            .child(
                Card::builder()
                    .width(Dimension::Percent(percentage))
                    .height(Dimension::Fill)
                    .background(Color::rgb(56, 189, 248))
                    .radius(4.0)
                    .build(),
            )
            .build();
        let mut children = Vec::new();
        if !self.label.is_empty() {
            children.push(
                Text::builder()
                    .value(self.label.clone())
                    .size(12.0)
                    .weight(600.0)
                    .build(),
            );
        }
        if self.show_value
            && let Some(value) = self.value
        {
            children.push(
                Text::builder()
                    .value(format!("{value:.0}%"))
                    .size(11.0)
                    .build(),
            );
        }
        children.push(track);
        let value_text = self
            .value
            .map(|v| format!("{v:.0} percent"))
            .unwrap_or_else(|| "In progress".to_owned());
        let mut semantics = Accessibility::new(AccessibilityRole::ProgressBar)
            .label(if self.label.is_empty() {
                "Progress".to_owned()
            } else {
                self.label
            })
            .value(value_text)
            .numeric_range(0.0, 100.0);
        if let Some(value) = self.value {
            semantics = semantics.with_numeric_value(value as f64);
        }
        let mut block = Column::builder()
            .gap(6.0)
            .children(children)
            .build()
            .with_accessibility(semantics);
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

pub struct Skeleton;
pub struct SkeletonBuilder {
    width: f32,
    height: f32,
    radius: f32,
    key: Option<u64>,
}
impl Skeleton {
    pub fn builder() -> SkeletonBuilder {
        SkeletonBuilder {
            width: 160.0,
            height: 14.0,
            radius: 5.0,
            key: None,
        }
    }
}
impl SkeletonBuilder {
    pub fn width(mut self, value: f32) -> Self {
        self.width = finite_non_negative(value, 160.0);
        self
    }
    pub fn height(mut self, value: f32) -> Self {
        self.height = finite_non_negative(value, 14.0);
        self
    }
    pub fn radius(mut self, value: f32) -> Self {
        self.radius = finite_non_negative(value, 5.0);
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let mut block = Card::builder()
            .width(self.width)
            .height(self.height)
            .radius(self.radius)
            .background(Color::rgb(55, 65, 81))
            .build()
            .with_accessibility(Accessibility::new(AccessibilityRole::Status).label("Loading"));
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

pub struct Avatar;
pub struct AvatarBuilder {
    name: String,
    initials: Option<String>,
    size: f32,
    key: Option<u64>,
}
impl Avatar {
    pub fn builder() -> AvatarBuilder {
        AvatarBuilder {
            name: String::new(),
            initials: None,
            size: 36.0,
            key: None,
        }
    }
}
impl AvatarBuilder {
    pub fn name(mut self, value: impl Into<String>) -> Self {
        self.name = value.into();
        self
    }
    pub fn initials(mut self, value: impl Into<String>) -> Self {
        self.initials = Some(value.into());
        self
    }
    pub fn size(mut self, value: f32) -> Self {
        self.size = finite_non_negative(value, 36.0).clamp(20.0, 96.0);
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let initials = self.initials.unwrap_or_else(|| derive_initials(&self.name));
        let block = Column::builder()
            .width(self.size)
            .height(self.size)
            .align(Alignment::Center)
            .justify(Justify::Center)
            .background(Color::rgb(37, 99, 130))
            .radius(self.size / 2.0)
            .children([Text::builder()
                .value(initials)
                .size((self.size * 0.34).clamp(10.0, 24.0))
                .weight(700.0)
                .color(Color::WHITE)
                .build()])
            .build()
            .with_accessibility(Accessibility::new(AccessibilityRole::Image).label(
                if self.name.is_empty() {
                    "User avatar".to_owned()
                } else {
                    format!("{0} avatar", self.name)
                },
            ));
        match self.key {
            Some(key) => block.with_key(key),
            None => block,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SeparatorOrientation {
    #[default]
    Horizontal,
    Vertical,
}
pub struct Separator;
pub struct SeparatorBuilder {
    orientation: SeparatorOrientation,
    thickness: f32,
    key: Option<u64>,
}
impl Separator {
    pub fn builder() -> SeparatorBuilder {
        SeparatorBuilder {
            orientation: SeparatorOrientation::Horizontal,
            thickness: 1.0,
            key: None,
        }
    }
}
impl SeparatorBuilder {
    pub fn orientation(mut self, value: SeparatorOrientation) -> Self {
        self.orientation = value;
        self
    }
    pub fn thickness(mut self, value: f32) -> Self {
        self.thickness = finite_non_negative(value, 1.0).clamp(1.0, 8.0);
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let (width, height) = match self.orientation {
            SeparatorOrientation::Horizontal => (Dimension::Fill, Dimension::Px(self.thickness)),
            SeparatorOrientation::Vertical => (Dimension::Px(self.thickness), Dimension::Fill),
        };
        let block = Block::new(BlockKind::Card)
            .with_layout(Layout {
                width,
                height,
                ..Layout::default()
            })
            .with_style(Style {
                background: Some(Color::rgb(75, 85, 99)),
                radius: 1.0,
                ..Style::default()
            })
            .with_accessibility(Accessibility::new(AccessibilityRole::Separator));
        match self.key {
            Some(key) => block.with_key(key),
            None => block,
        }
    }
}

pub struct Kbd;
pub struct KbdBuilder {
    keys: Vec<String>,
    key: Option<u64>,
}
impl Kbd {
    pub fn builder() -> KbdBuilder {
        KbdBuilder {
            keys: Vec::new(),
            key: None,
        }
    }
}
impl KbdBuilder {
    pub fn keycap(mut self, value: impl Into<String>) -> Self {
        self.keys.push(value.into());
        self
    }
    pub fn keys(mut self, values: impl IntoIterator<Item = String>) -> Self {
        self.keys.extend(values);
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let labels = if self.keys.is_empty() {
            vec!["Key".to_owned()]
        } else {
            self.keys
        };
        let children = labels
            .iter()
            .map(|label| {
                Card::builder()
                    .padding(5.0)
                    .radius(4.0)
                    .background(Color::rgb(45, 52, 64))
                    .border_color(Color::rgb(88, 98, 112))
                    .border_width(1.0)
                    .children([Text::builder()
                        .value(label.clone())
                        .size(10.0)
                        .weight(600.0)
                        .color(Color::rgb(229, 231, 235))
                        .build()])
                    .build()
            })
            .collect::<Vec<_>>();
        let label = labels.join(" + ");
        let mut block = Row::builder()
            .gap(4.0)
            .align(Alignment::Center)
            .children(children)
            .build()
            .with_accessibility(
                Accessibility::new(AccessibilityRole::Group)
                    .label(format!("Keyboard shortcut: {label}")),
            );
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

pub struct Breadcrumbs;
pub struct BreadcrumbsBuilder {
    items: Vec<String>,
    on_navigate: Option<ValueAction<usize>>,
    key: Option<u64>,
}
impl Breadcrumbs {
    pub fn builder() -> BreadcrumbsBuilder {
        BreadcrumbsBuilder {
            items: Vec::new(),
            on_navigate: None,
            key: None,
        }
    }
}
impl BreadcrumbsBuilder {
    pub fn items(mut self, values: impl IntoIterator<Item = String>) -> Self {
        self.items.extend(values);
        self
    }
    pub fn item(mut self, value: impl Into<String>) -> Self {
        self.items.push(value.into());
        self
    }
    pub fn on_navigate(mut self, callback: impl Fn(usize) + Send + Sync + 'static) -> Self {
        self.on_navigate = Some(ValueAction::new(callback));
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let count = self.items.len();
        let mut children = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            if index > 0 {
                children.push(
                    Text::builder()
                        .value("/")
                        .size(11.0)
                        .color(Color::rgb(107, 114, 128))
                        .build(),
                );
            }
            if index + 1 == count {
                children.push(
                    Text::builder()
                        .value(item.clone())
                        .size(12.0)
                        .weight(600.0)
                        .build(),
                );
            } else if let Some(callback) = self.on_navigate.clone() {
                let destination = index;
                children.push(
                    Button::builder()
                        .label(item.clone())
                        .variant(Variant::Link)
                        .on_press(move || callback.invoke(destination))
                        .build(),
                );
            } else {
                children.push(Text::builder().value(item.clone()).size(12.0).build());
            }
        }
        let mut block = Row::builder()
            .gap(6.0)
            .align(Alignment::Center)
            .children(children)
            .build()
            .with_accessibility(
                Accessibility::new(AccessibilityRole::Navigation).label("Breadcrumb"),
            );
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

pub struct EmptyState;
pub struct EmptyStateBuilder {
    title: String,
    description: String,
    action_label: Option<String>,
    on_action: Option<Action>,
    key: Option<u64>,
}
impl EmptyState {
    pub fn builder() -> EmptyStateBuilder {
        EmptyStateBuilder {
            title: String::new(),
            description: String::new(),
            action_label: None,
            on_action: None,
            key: None,
        }
    }
}
impl EmptyStateBuilder {
    pub fn title(mut self, value: impl Into<String>) -> Self {
        self.title = value.into();
        self
    }
    pub fn description(mut self, value: impl Into<String>) -> Self {
        self.description = value.into();
        self
    }
    pub fn action_label(mut self, value: impl Into<String>) -> Self {
        self.action_label = Some(value.into());
        self
    }
    pub fn on_action(mut self, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_action = Some(Action::new(callback));
        self
    }
    /// Convenience setter for an action label and its callback.
    pub fn action(
        mut self,
        label: impl Into<String>,
        callback: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        self.action_label = Some(label.into());
        self.on_action = Some(Action::new(callback));
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let title = self.title;
        let mut children = vec![
            Text::builder()
                .value(title.clone())
                .size(16.0)
                .weight(700.0)
                .build(),
            Text::builder()
                .value(self.description.clone())
                .size(12.0)
                .color(Color::rgb(156, 163, 175))
                .build(),
        ];
        if let (Some(label), Some(action)) = (self.action_label, self.on_action) {
            children.push(
                Button::builder()
                    .label(label)
                    .variant(Variant::Secondary)
                    .on_press(move || action.invoke())
                    .build(),
            );
        }
        let mut block = Column::builder()
            .gap(10.0)
            .padding(20.0)
            .align(Alignment::Center)
            .justify(Justify::Center)
            .background(Color::rgb(28, 33, 42))
            .radius(10.0)
            .children(children)
            .build()
            .with_accessibility(
                Accessibility::new(AccessibilityRole::Group)
                    .label(title)
                    .description(self.description),
            );
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

pub struct MetricCard;
pub struct MetricCardBuilder {
    label: String,
    value: String,
    detail: Option<String>,
    tone: BadgeTone,
    key: Option<u64>,
}
impl MetricCard {
    pub fn builder() -> MetricCardBuilder {
        MetricCardBuilder {
            label: String::new(),
            value: String::new(),
            detail: None,
            tone: BadgeTone::Neutral,
            key: None,
        }
    }
}
impl MetricCardBuilder {
    pub fn label(mut self, value: impl Into<String>) -> Self {
        self.label = value.into();
        self
    }
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }
    pub fn detail(mut self, value: impl Into<String>) -> Self {
        self.detail = Some(value.into());
        self
    }
    pub fn tone(mut self, value: BadgeTone) -> Self {
        self.tone = value;
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let mut children = vec![
            Text::builder()
                .value(self.label.clone())
                .size(11.0)
                .color(Color::rgb(156, 163, 175))
                .weight(600.0)
                .build(),
            Text::builder()
                .value(self.value.clone())
                .size(24.0)
                .weight(700.0)
                .build(),
        ];
        if let Some(detail) = self.detail {
            children.push(
                Badge::builder()
                    .label(detail)
                    .tone(self.tone)
                    .size(BadgeSize::Small)
                    .build(),
            );
        }
        let mut block = Card::builder()
            .gap(8.0)
            .padding(14.0)
            .radius(9.0)
            .background(Color::rgb(31, 37, 47))
            .border_color(Color::rgb(55, 65, 81))
            .border_width(1.0)
            .children(children)
            .build()
            .with_accessibility(
                Accessibility::new(AccessibilityRole::Group)
                    .label(format!("{}: {}", self.label, self.value)),
            );
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TabsVariant {
    #[default]
    Default,
    Underline,
    Pill,
    Outline,
    Segmented,
}

#[derive(Clone, Debug)]
pub(crate) struct TabsProps {
    pub selected: Signal<usize>,
    pub labels: Vec<String>,
    pub gap: f32,
    pub variant: TabsVariant,
}

pub struct Tabs;
pub struct TabsBuilder {
    selected: Option<Signal<usize>>,
    pages: Vec<(String, Block)>,
    gap: f32,
    variant: TabsVariant,
    key: Option<u64>,
}
impl Tabs {
    pub fn builder() -> TabsBuilder {
        TabsBuilder {
            selected: None,
            pages: Vec::new(),
            gap: 8.0,
            variant: TabsVariant::Default,
            key: None,
        }
    }
}
impl TabsBuilder {
    pub fn selected(mut self, value: Signal<usize>) -> Self {
        self.selected = Some(value);
        self
    }
    pub fn page(mut self, label: impl Into<String>, content: Block) -> Self {
        self.pages.push((label.into(), content));
        self
    }
    pub fn gap(mut self, value: f32) -> Self {
        self.gap = finite_non_negative(value, 8.0);
        self
    }
    pub fn variant(mut self, value: TabsVariant) -> Self {
        self.variant = value;
        self
    }
    pub fn key(mut self, value: u64) -> Self {
        self.key = Some(value);
        self
    }
    pub fn build(self) -> Block {
        let selected = self
            .selected
            .expect("TabsBuilder requires a selected-page Signal");
        let labels = self.pages.iter().map(|(label, _)| label.clone()).collect();
        let pages = self
            .pages
            .into_iter()
            .map(|(_, block)| block)
            .collect::<Vec<_>>();
        let mut block = Block::container(BlockKind::Tabs, pages).with_payload(TabsProps {
            selected,
            labels,
            gap: self.gap,
            variant: self.variant,
        });
        if let Some(key) = self.key {
            block = block.with_key(key);
        }
        block
    }
}

fn finite_non_negative(value: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        fallback
    }
}

fn derive_initials(name: &str) -> String {
    let initials = name
        .split_whitespace()
        .filter_map(|part| part.chars().next())
        .take(2)
        .collect::<String>()
        .to_uppercase();
    if initials.is_empty() {
        "U".to_owned()
    } else {
        initials
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tier_one_builders_produce_expected_block_kinds() {
        let (text_signal, _text_lease) = Signal::new_owned(String::from("selected"));
        let (bool_signal, _bool_lease) = Signal::new_owned(false);
        let (float_signal, _float_lease) = GpuSignal::new_owned(1.0_f32);
        let scene = SceneHandle::default();
        let (page_signal, _page_lease) = Signal::new_owned(0_usize);

        let blocks = [
            Row::builder()
                .gap(8.0)
                .child(Text::builder().value("row").build())
                .build(),
            Column::builder()
                .child(Text::builder().value("column").build())
                .build(),
            Stack::builder()
                .child(Text::builder().value("stack").build())
                .build(),
            Card::builder()
                .child(Text::builder().value("card").build())
                .build(),
            Text::builder().value(text_signal).build(),
            Button::builder().label("Continue").build(),
            Input::builder()
                .value("query")
                .placeholder("Search")
                .build(),
            Toggle::builder().value(bool_signal).build(),
            Slider::builder()
                .value(float_signal)
                .min(0.1)
                .max(5.0)
                .build(),
            Select::builder().options(["One", "Two"]).build(),
            Modal::builder().open(true).title("Dialog").build(),
            Navigation::builder()
                .selected(page_signal)
                .page("Home", Block::empty())
                .build(),
            Tabs::builder()
                .selected(page_signal)
                .page("Home", Block::empty())
                .build(),
            Viewport3D::builder().scene(scene).build(),
        ];

        let expected = [
            BlockKind::Row,
            BlockKind::Column,
            BlockKind::Stack,
            BlockKind::Card,
            BlockKind::Text,
            BlockKind::Button,
            BlockKind::Input,
            BlockKind::Toggle,
            BlockKind::Slider,
            BlockKind::Select,
            BlockKind::Modal,
            BlockKind::Navigation,
            BlockKind::Tabs,
            BlockKind::Viewport3D,
        ];

        for (block, kind) in blocks.iter().zip(expected) {
            assert_eq!(block.kind(), kind);
        }
    }

    #[test]
    fn tier_two_recipes_produce_block_trees() {
        let inspector = InspectorPanel::builder()
            .title("Inspector")
            .children([Text::builder().value("Details").build()])
            .build();
        assert_eq!(inspector.kind(), BlockKind::Column);
        assert_eq!(inspector.children().len(), 2);

        let toolbar = Toolbar::builder()
            .children([Button::builder().label("Save").build()])
            .build();
        assert_eq!(toolbar.kind(), BlockKind::Row);

        let workspace = SplitWorkspace::builder()
            .left(Text::builder().value("Canvas").build())
            .right(Text::builder().value("Properties").build())
            .build();
        assert_eq!(workspace.kind(), BlockKind::Row);
        assert_eq!(workspace.children().len(), 2);

        let hierarchy = SceneHierarchy::builder()
            .scene(SceneHandle::default())
            .build();
        assert_eq!(hierarchy.kind(), BlockKind::Column);
    }

    #[test]
    fn scene_hierarchy_builds_stable_node_rows_and_reads_shared_selection() {
        use ui_viewport3d::{Scene, SceneNode};

        let mut scene = Scene::new();
        let mut root = SceneNode::new("Root").expect("root node should be valid");
        let root_id = root.id();
        root.add_child(SceneNode::new("Child").expect("child node should be valid"));
        scene.add_root(root).expect("root insertion should succeed");

        let child_id = scene.hierarchy_entries()[1].id;
        let selection = SceneSelection::default();
        let hierarchy = SceneHierarchy::builder()
            .entries(scene.hierarchy_entries())
            .selection(selection.clone())
            .on_select_node(|_| {})
            .indent_step(16.0)
            .build();

        assert_eq!(hierarchy.kind(), BlockKind::Column);
        // Scene title, then one button row per node in the flattened hierarchy.
        assert_eq!(hierarchy.children().len(), 3);
        let child_row = hierarchy.children()[2]
            .payload::<ButtonProps>()
            .expect("hierarchy entries should render as button rows");
        child_row
            .on_press
            .as_ref()
            .expect("node rows should be interactive")
            .invoke();
        assert_eq!(
            selection
                .selected()
                .expect("selection lock should be available"),
            Some(child_id)
        );
        assert!(scene.node(root_id).is_some());
    }

    #[test]
    fn page_navigation_builds_ordered_pages_and_uses_the_selected_signal() {
        let (selected, _lease) = Signal::new_owned(1_usize);
        let navigation = Navigation::builder()
            .selected(selected)
            .sidebar_width(200.0)
            .gap(18.0)
            .page("Overview", Text::builder().value("Overview page").build())
            .page(
                "Components",
                Text::builder().value("Components page").build(),
            )
            .build();

        assert_eq!(navigation.kind(), BlockKind::Navigation);
        assert_eq!(navigation.children().len(), 2);
        let props = navigation
            .payload::<NavigationProps>()
            .expect("navigation metadata is stored on the block");
        assert_eq!(props.labels.len(), 2);
        assert_eq!(props.labels[0], "Overview");
        assert_eq!(props.labels[1], "Components");
        assert_eq!(props.sidebar_width, 200.0);
        assert_eq!(props.gap, 18.0);
        assert_eq!(props.selected.try_get(), Some(1));

        assert!(selected.set_if_alive(0));
        assert_eq!(props.selected.try_get(), Some(0));
    }

    #[test]
    fn viewport_builder_accepts_a_gpui_frame_stream() {
        let stream = ViewportFrameStream::new();
        let block = Viewport3D::builder().frame_stream(stream).build();
        assert_eq!(block.kind(), BlockKind::Viewport3D);
        let props = block
            .payload::<Viewport3DProps>()
            .expect("viewport metadata is stored on the block");
        assert!(props.frame_stream.is_some());
    }

    #[test]
    fn custom_factory_is_stored_as_a_custom_block() {
        let block = Custom::builder()
            .factory(|| gpui_kit::component::button::Button::new("custom-factory"))
            .build();
        assert_eq!(block.kind(), BlockKind::Custom);
    }
    #[test]
    fn phase11_component_builders_emit_semantic_blocks() {
        let badge = Badge::builder()
            .label("Healthy")
            .tone(BadgeTone::Success)
            .build();
        assert_eq!(
            badge.accessibility().unwrap().role(),
            AccessibilityRole::Status
        );
        let progress = Progress::builder()
            .label("Uploading")
            .value(120.0)
            .show_value(true)
            .build();
        assert_eq!(
            progress.accessibility().unwrap().value_text(),
            Some("100 percent")
        );
        let avatar = Avatar::builder().name("Ada Lovelace").build();
        assert_eq!(
            avatar.accessibility().unwrap().label_text(),
            Some("Ada Lovelace avatar")
        );
        let separator = Separator::builder()
            .orientation(SeparatorOrientation::Vertical)
            .build();
        assert_eq!(
            separator.accessibility().unwrap().role(),
            AccessibilityRole::Separator
        );
        let metric = MetricCard::builder()
            .label("FPS")
            .value("120")
            .detail("Stable")
            .build();
        assert_eq!(
            metric.accessibility().unwrap().label_text(),
            Some("FPS: 120")
        );
        let empty = EmptyState::builder()
            .title("No assets")
            .description("Import a model to begin")
            .action_label("Import")
            .on_action(|| {})
            .build();
        assert_eq!(
            empty.accessibility().unwrap().label_text(),
            Some("No assets")
        );
        assert_eq!(empty.children().len(), 3);
        let alert = Alert::builder()
            .title("Saved")
            .message("All changes were persisted")
            .tone(AlertTone::Success)
            .build();
        assert_eq!(
            alert.accessibility().unwrap().role(),
            AccessibilityRole::Status
        );
        let skeleton = Skeleton::builder().width(0.0).height(12.0).build();
        assert_eq!(
            skeleton.accessibility().unwrap().label_text(),
            Some("Loading")
        );
        let shortcut = Kbd::builder().keycap("Ctrl").keycap("K").build();
        assert_eq!(shortcut.children().len(), 2);
        let crumbs = Breadcrumbs::builder()
            .item("Projects")
            .item("Models")
            .on_navigate(|_| {})
            .build();
        assert_eq!(
            crumbs.accessibility().unwrap().role(),
            AccessibilityRole::Navigation
        );
    }

    #[test]
    fn phase11_tabs_keep_pages_and_signal_metadata() {
        let (selected, _lease) = Signal::new_owned(0usize);
        let tabs = Tabs::builder()
            .selected(selected)
            .page("First", Block::empty())
            .page("Second", Block::empty())
            .build();
        assert_eq!(tabs.kind(), BlockKind::Tabs);
        assert_eq!(tabs.children().len(), 2);
    }
}
