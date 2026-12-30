use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::component::Disableable;
use gpui_kit::component::button::{Button as KitButton, ButtonVariants};
use gpui_kit::component::input::{Input as KitInput, InputEvent, InputState};
use gpui_kit::component::slider::{Slider as KitSlider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch as KitSwitch;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, Role, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
    relative, rgba,
};
use ui_core::{AccessibilityRole, Block, BlockKind, Dimension, Justify, LayoutDirection};
use ui_viewport3d::{ViewportPointerButton, ViewportPointerPosition};

use crate::viewport_host::ViewportFrameSubscription;

use crate::widgets::{
    ButtonProps, CustomProps, InputProps, ModalProps, NavigationProps, SelectProps, SliderProps,
    TabsProps, TabsVariant, TextProps, TextSignalSource, ToggleProps, ToggleValue, ValueAction,
    Viewport3DProps,
};

#[derive(Default)]
struct MetricsInner {
    root_render_calls: AtomicU64,
    container_build_calls: AtomicU64,
    text_leaf_render_calls: AtomicU64,
}

/// Renderer instrumentation. `root_render_calls` measures root-view render
/// invocations, `container_build_calls` measures toolkit container-tree builds,
/// and `text_leaf_render_calls` measures independent reactive leaf renders.
/// These are toolkit rebuild counters, not GPUI compositor/GPU frame counts or
/// measurements of GPUI's internal layout solver.
#[derive(Clone, Default)]
pub struct UiMetrics(Arc<MetricsInner>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UiMetricsSnapshot {
    pub root_render_calls: u64,
    pub container_build_calls: u64,
    pub text_leaf_render_calls: u64,
}

impl UiMetrics {
    pub fn snapshot(&self) -> UiMetricsSnapshot {
        UiMetricsSnapshot {
            root_render_calls: self.0.root_render_calls.load(Ordering::Relaxed),
            container_build_calls: self.0.container_build_calls.load(Ordering::Relaxed),
            text_leaf_render_calls: self.0.text_leaf_render_calls.load(Ordering::Relaxed),
        }
    }
}

type NodePath = Vec<u64>;

struct InputControl {
    state: Entity<InputState>,
    _subscription: gpui_kit::Subscription,
    _model_subscription: Option<Box<dyn Send + Sync + 'static>>,
}

struct SliderControl {
    state: Entity<SliderState>,
    _subscription: gpui_kit::Subscription,
    _model_subscription: Option<Box<dyn Send + Sync + 'static>>,
}

struct NavigationControl {
    _subscription: Box<dyn Send + Sync + 'static>,
}

/// Retained GPUI view for a single Text(Signal<T>) leaf. It receives normal
/// Signal updates through a channel and notifies only this entity.
struct SignalTextLeaf {
    value: SharedString,
    color: Option<ui_core::Color>,
    size: Option<f32>,
    weight: Option<f32>,
    _signal_subscription: Box<dyn Send + Sync + 'static>,
    metrics: UiMetrics,
}

impl SignalTextLeaf {
    fn new(
        source: Arc<dyn TextSignalSource>,
        color: Option<ui_core::Color>,
        size: Option<f32>,
        weight: Option<f32>,
        metrics: UiMetrics,
        cx: &mut Context<Self>,
    ) -> Self {
        let (sender, receiver) = async_channel::unbounded::<String>();
        let sender_for_signal = sender.clone();
        let subscription = source
            .subscribe(Arc::new(move |value| {
                let _ = sender_for_signal.try_send(value);
            }))
            .unwrap_or_else(|| Box::new(()));

        let initial = source.current().unwrap_or_default();
        cx.spawn(async move |this, cx| {
            while let Ok(value) = receiver.recv().await {
                if this
                    .update(cx, |leaf, cx| {
                        leaf.value = value.into();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();

        drop(sender);
        Self {
            value: initial.into(),
            color,
            size,
            weight,
            _signal_subscription: subscription,
            metrics,
        }
    }
}

impl Render for SignalTextLeaf {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.metrics
            .0
            .text_leaf_render_calls
            .fetch_add(1, Ordering::Relaxed);
        let mut element = div().child(self.value.clone());
        if let Some(color) = self.color {
            element = element.text_color(to_gpui_color(color));
        }
        if let Some(size) = self.size {
            element = element.text_size(px(size.max(1.0)));
        }
        if let Some(weight) = self.weight {
            if weight >= 700.0 {
                element = element.font_weight(gpui_kit::FontWeight::BOLD);
            } else if weight >= 600.0 {
                element = element.font_weight(gpui_kit::FontWeight::SEMIBOLD);
            } else if weight >= 500.0 {
                element = element.font_weight(gpui_kit::FontWeight::MEDIUM);
            }
        }
        element
    }
}

/// GPUI entity that owns the immutable block tree and caches stateful leaves.
pub(crate) struct UiRoot {
    root: Block,
    metrics: UiMetrics,
    text_leaves: HashMap<NodePath, Entity<SignalTextLeaf>>,
    inputs: HashMap<NodePath, InputControl>,
    sliders: HashMap<NodePath, SliderControl>,
    toggles: HashMap<NodePath, Entity<ToggleLeaf>>,
    selects: HashMap<NodePath, Entity<SelectLeaf>>,
    navigation_controls: HashMap<NodePath, NavigationControl>,
    viewport_controls: HashMap<NodePath, ViewportFrameSubscription>,
    viewport_images: HashMap<NodePath, Arc<gpui_kit::RenderImage>>,
    modal_open: HashMap<NodePath, bool>,
}

impl UiRoot {
    pub(crate) fn with_metrics(root: Block, metrics: UiMetrics) -> Self {
        Self {
            root,
            metrics,
            text_leaves: HashMap::new(),
            inputs: HashMap::new(),
            sliders: HashMap::new(),
            toggles: HashMap::new(),
            selects: HashMap::new(),
            navigation_controls: HashMap::new(),
            viewport_controls: HashMap::new(),
            viewport_images: HashMap::new(),
            modal_open: HashMap::new(),
        }
    }

    fn render_node(
        &mut self,
        block: &Block,
        path: &NodePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut element = match block.kind() {
            BlockKind::Empty => div().into_any_element(),
            BlockKind::Text => self.render_text(block, path, cx),
            BlockKind::Button => self.render_button(block, path),
            BlockKind::Input => self.render_input(block, path, window, cx),
            BlockKind::Toggle => self.render_toggle(block, path, cx),
            BlockKind::Slider => self.render_slider(block, path, window, cx),
            BlockKind::Select => self.render_select(block, path, cx),
            BlockKind::Modal => self.render_modal(block, path, window, cx),
            BlockKind::Navigation => self.render_navigation(block, path, window, cx),
            BlockKind::Tabs => self.render_tabs(block, path, window, cx),
            BlockKind::Viewport3D => self.render_viewport(block, path, cx),
            BlockKind::Custom => self.render_custom(block, window, cx),
            BlockKind::Row | BlockKind::Column | BlockKind::Stack | BlockKind::Card => {
                self.render_container(block, path, window, cx)
            }
        };
        if let Some(semantics) = block.accessibility() {
            let role = match semantics.role() {
                AccessibilityRole::Button => Role::Button,
                AccessibilityRole::Link => Role::Link,
                AccessibilityRole::Heading => Role::Heading,
                AccessibilityRole::Image => Role::Image,
                AccessibilityRole::TextInput => Role::TextInput,
                AccessibilityRole::Switch => Role::Switch,
                AccessibilityRole::Slider => Role::Slider,
                AccessibilityRole::ProgressBar => Role::ProgressIndicator,
                AccessibilityRole::Status => Role::Status,
                AccessibilityRole::Alert => Role::Alert,
                AccessibilityRole::Navigation => Role::Navigation,
                AccessibilityRole::TabList => Role::TabList,
                AccessibilityRole::Tab => Role::Tab,
                AccessibilityRole::TabPanel => Role::TabPanel,
                AccessibilityRole::List => Role::List,
                AccessibilityRole::ListItem => Role::ListItem,
                AccessibilityRole::Separator => Role::Splitter,
                AccessibilityRole::Dialog => Role::Dialog,
                AccessibilityRole::Toolbar => Role::Toolbar,
                AccessibilityRole::Generic => Role::GenericContainer,
                AccessibilityRole::Group => Role::Group,
            };
            let mut wrapper = div()
                .id(stable_id("accessible-node", path))
                .role(role)
                .child(element);
            if let Some(label) = semantics.label_text() {
                wrapper = wrapper.aria_label(label.to_owned());
            }
            if let Some(description) = semantics.description_text() {
                wrapper = wrapper.aria_description(description.to_owned());
            }
            if let Some(selected) = semantics.selected_state() {
                wrapper = wrapper.aria_selected(selected);
            }
            if let Some(expanded) = semantics.expanded_state() {
                wrapper = wrapper.aria_expanded(expanded);
            }
            if let Some(numeric_value) = semantics.numeric_value() {
                wrapper = wrapper.aria_numeric_value(numeric_value);
            }
            if let Some(minimum) = semantics.min_numeric_value() {
                wrapper = wrapper.aria_min_numeric_value(minimum);
            }
            if let Some(maximum) = semantics.max_numeric_value() {
                wrapper = wrapper.aria_max_numeric_value(maximum);
            }
            if let Some(value) = semantics.value_text() {
                wrapper = wrapper.aria_value(value.to_owned());
            }
            if let Some(level) = semantics.heading_level_value() {
                wrapper = wrapper.aria_level(level as usize);
            }
            if let Some(position) = semantics.position_in_set_value() {
                wrapper = wrapper.aria_position_in_set(position as usize);
            }
            if let Some(size) = semantics.set_size_value() {
                wrapper = wrapper.aria_size_of_set(size as usize);
            }
            element = wrapper.into_any_element();
        }
        element
    }

    fn render_text(
        &mut self,
        block: &Block,
        path: &NodePath,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(props) = block.payload::<TextProps>() else {
            return div().child("[Text: invalid payload]").into_any_element();
        };
        if let Some(source) = props.content.signal_source() {
            let leaf = if let Some(existing) = self.text_leaves.get(path) {
                existing.clone()
            } else {
                let metrics = self.metrics.clone();
                let color = props.color;
                let size = props.size;
                let weight = props.weight;
                let entity =
                    cx.new(|cx| SignalTextLeaf::new(source, color, size, weight, metrics, cx));
                self.text_leaves.insert(path.clone(), entity.clone());
                entity
            };
            return leaf.into_any_element();
        }

        let value = props.content.current().unwrap_or_default();
        let mut element = div().child(value);
        if let Some(color) = props.color {
            element = element.text_color(to_gpui_color(color));
        }
        if let Some(size) = props.size {
            element = element.text_size(px(size.max(1.0)));
        }
        if let Some(weight) = props.weight {
            if weight >= 700.0 {
                element = element.font_weight(gpui_kit::FontWeight::BOLD);
            } else if weight >= 600.0 {
                element = element.font_weight(gpui_kit::FontWeight::SEMIBOLD);
            } else if weight >= 500.0 {
                element = element.font_weight(gpui_kit::FontWeight::MEDIUM);
            }
        }
        element.into_any_element()
    }

    fn render_button(&mut self, block: &Block, path: &NodePath) -> AnyElement {
        let Some(props) = block.payload::<ButtonProps>() else {
            return div().child("[Button: invalid payload]").into_any_element();
        };
        let id = stable_id("button", path);
        let label = props.label.clone();
        let action = props.on_press.clone();
        let mut button = KitButton::new(id).label(label);
        button = match props.variant {
            ui_core::Variant::Primary => button.primary(),
            ui_core::Variant::Secondary => button.secondary(),
            ui_core::Variant::Destructive => button.danger(),
            ui_core::Variant::Outline => button.outline(),
            ui_core::Variant::Ghost => button.ghost(),
            ui_core::Variant::Link => button.link(),
        };
        if props.disabled {
            button = button.disabled(true);
        }
        button
            .on_click(move |_, _, _| {
                if let Some(action) = &action {
                    action.invoke();
                }
            })
            .into_any_element()
    }

    fn render_input(
        &mut self,
        block: &Block,
        path: &NodePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(props) = block.payload::<InputProps>() else {
            return div().child("[Input: invalid payload]").into_any_element();
        };
        if !self.inputs.contains_key(path) {
            let value_model = props.value.clone();
            let callback = props.on_change.clone();
            let initial = value_model.current();
            let placeholder = props.placeholder.clone();
            let state = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(initial)
            });

            let (model_sender, model_receiver) = async_channel::unbounded::<String>();
            let model_sender_for_signal = model_sender.clone();
            let model_subscription = value_model.subscribe(move |value| {
                let _ = model_sender_for_signal.try_send(value);
            });
            let sync_path = path.clone();
            cx.spawn_in(window, async move |this, cx| {
                while let Ok(value) = model_receiver.recv().await {
                    if this
                        .update_in(cx, |root, window, cx| {
                            if let Some(state) = root
                                .inputs
                                .get(&sync_path)
                                .map(|control| control.state.clone())
                            {
                                state.update(cx, |input, cx| {
                                    if input.value() != value {
                                        input.set_value(value.clone(), window, cx);
                                    }
                                });
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            drop(model_sender);

            let subscription = cx.subscribe_in(
                &state,
                window,
                move |_, state, event: &InputEvent, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        let value = state.read(cx).value().to_string();
                        value_model.update(value.clone());
                        if let Some(callback) = &callback {
                            callback.invoke(value);
                        }
                    }
                },
            );
            self.inputs.insert(
                path.clone(),
                InputControl {
                    state,
                    _subscription: subscription,
                    _model_subscription: model_subscription,
                },
            );
        }
        let control = self.inputs.get(path).expect("inserted input control");
        KitInput::new(&control.state)
            .id(stable_id("input", path))
            .disabled(props.disabled)
            .into_any_element()
    }

    fn render_toggle(
        &mut self,
        block: &Block,
        path: &NodePath,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(props) = block.payload::<ToggleProps>() else {
            return div().child("[Toggle: invalid payload]").into_any_element();
        };
        let leaf = if let Some(existing) = self.toggles.get(path) {
            existing.clone()
        } else {
            let entity = cx.new(|cx| ToggleLeaf::new(props.clone(), stable_id("toggle", path), cx));
            self.toggles.insert(path.clone(), entity.clone());
            entity
        };
        leaf.into_any_element()
    }

    fn render_slider(
        &mut self,
        block: &Block,
        path: &NodePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(props) = block.payload::<SliderProps>() else {
            return div().child("[Slider: invalid payload]").into_any_element();
        };
        if !self.sliders.contains_key(path) {
            let model = props.value;
            let callback = props.on_change.clone();
            let min = props.min;
            let max = props.max;
            let step = props.step;
            let initial = model.current().clamp(min, max);
            let state = cx.new(|_| {
                SliderState::new()
                    .min(min)
                    .max(max)
                    .step(step)
                    .default_value(initial)
            });

            let (model_sender, model_receiver) = async_channel::unbounded::<f32>();
            let model_sender_for_signal = model_sender.clone();
            let model_subscription = model.subscribe(move |value| {
                let _ = model_sender_for_signal.try_send(value);
            });
            let sync_path = path.clone();
            cx.spawn_in(window, async move |this, cx| {
                while let Ok(value) = model_receiver.recv().await {
                    if this
                        .update_in(cx, |root, window, cx| {
                            if let Some(state) = root
                                .sliders
                                .get(&sync_path)
                                .map(|control| control.state.clone())
                            {
                                let current = state.read(cx).value().start();
                                if (current - value).abs() > f32::EPSILON {
                                    state.update(cx, |slider, cx| {
                                        slider.set_value(value, window, cx)
                                    });
                                }
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
            drop(model_sender);

            let subscription = cx.subscribe(&state, move |_, _, event: &SliderEvent, _| {
                if let SliderEvent::Change(value) = event {
                    let next = value.start();
                    model.update(next);
                    if let Some(callback) = &callback {
                        callback.invoke(next);
                    }
                }
            });
            self.sliders.insert(
                path.clone(),
                SliderControl {
                    state,
                    _subscription: subscription,
                    _model_subscription: model_subscription,
                },
            );
        }
        let control = self.sliders.get(path).expect("inserted slider control");
        KitSlider::new(&control.state)
            .w(px(220.0))
            .disabled(props.disabled)
            .into_any_element()
    }

    fn render_select(
        &mut self,
        block: &Block,
        path: &NodePath,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(props) = block.payload::<SelectProps>() else {
            return div().child("[Select: invalid payload]").into_any_element();
        };
        let leaf = if let Some(existing) = self.selects.get(path) {
            existing.clone()
        } else {
            let entity = cx.new(|_| SelectLeaf::new(props.clone(), stable_id("select", path)));
            self.selects.insert(path.clone(), entity.clone());
            entity
        };
        leaf.into_any_element()
    }

    fn render_modal(
        &mut self,
        block: &Block,
        path: &NodePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(props) = block.payload::<ModalProps>() else {
            return div().into_any_element();
        };
        let open = *self.modal_open.entry(path.clone()).or_insert(props.open);
        if !open {
            return div().into_any_element();
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(18.0))
            .bg(rgba(0x20242BFF))
            .rounded(px(10.0))
            .child(props.title.clone());
        for (index, child) in block.children().iter().enumerate() {
            let mut child_path = path.clone();
            child_path.push(index as u64 + 1);
            panel = panel.child(self.render_node(child, &child_path, window, cx));
        }

        let weak = cx.weak_entity();
        let modal_path = path.clone();
        let close_action = props.on_close.clone();
        let close = KitButton::new(stable_id("modal-close", path))
            .label("Close")
            .on_click(move |_, _, app| {
                if let Some(action) = &close_action {
                    action.invoke();
                }
                let _ = weak.update(app, |root, cx| {
                    root.modal_open.insert(modal_path.clone(), false);
                    cx.notify();
                });
            });
        panel = panel.child(close);

        div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .bg(rgba(0x00000099))
            .child(panel)
            .into_any_element()
    }

    fn render_navigation(
        &mut self,
        block: &Block,
        path: &NodePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(props) = block.payload::<NavigationProps>() else {
            return div()
                .child("[Navigation: invalid payload]")
                .into_any_element();
        };

        let page_count = block.children().len().min(props.labels.len());
        if page_count == 0 {
            return div()
                .child("[Navigation: add at least one page]")
                .into_any_element();
        }

        // Subscribe once per retained navigation node. The channel is important:
        // Signal callbacks may run on arbitrary application threads, while GPUI
        // entity updates must be scheduled through the entity context.
        if let std::collections::hash_map::Entry::Vacant(entry) =
            self.navigation_controls.entry(path.clone())
        {
            let (sender, receiver) = async_channel::unbounded::<usize>();
            let sender_for_signal = sender.clone();
            if let Some(subscription) = props.selected.subscribe(move |index| {
                let _ = sender_for_signal.try_send(index);
            }) {
                cx.spawn(async move |this, cx| {
                    while receiver.recv().await.is_ok() {
                        if this.update(cx, |_root, cx| cx.notify()).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                drop(sender);
                entry.insert(NavigationControl {
                    _subscription: Box::new(subscription),
                });
            } else {
                drop(sender);
            }
        }

        let Some(requested_index) = props.selected.try_get() else {
            return div()
                .child("[Navigation: selected-page signal is no longer alive]")
                .into_any_element();
        };
        let selected_index = requested_index.min(page_count - 1);

        let mut sidebar = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .w(px(props.sidebar_width));
        for (index, label) in props.labels.iter().take(page_count).enumerate() {
            let mut item_path = path.clone();
            item_path.push(0x4E41_5600 + index as u64);
            let button =
                KitButton::new(stable_id("navigation-item", &item_path)).label(label.clone());
            let button = if index == selected_index {
                button.primary()
            } else {
                button.ghost()
            };
            let selected = props.selected;
            sidebar = sidebar.child(button.on_click(move |_, _, _| {
                selected.set_if_alive(index);
            }));
        }

        let selected_page = &block.children()[selected_index];
        let mut page_path = path.clone();
        page_path.push(
            selected_page
                .key()
                .unwrap_or(0x5041_0000 + selected_index as u64),
        );
        let page = self.render_node(selected_page, &page_path, window, cx);

        div()
            .flex()
            .flex_row()
            .w_full()
            .gap(px(props.gap))
            .child(sidebar)
            .child(div().flex().flex_col().flex_1().min_w(px(0.0)).child(page))
            .into_any_element()
    }

    fn render_tabs(
        &mut self,
        block: &Block,
        path: &NodePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(props) = block.payload::<TabsProps>() else {
            return div().child("[Tabs: invalid payload]").into_any_element();
        };
        let page_count = block.children().len().min(props.labels.len());
        if page_count == 0 {
            return div()
                .child("[Tabs: add at least one page]")
                .into_any_element();
        }
        if let std::collections::hash_map::Entry::Vacant(entry) =
            self.navigation_controls.entry(path.clone())
        {
            let (sender, receiver) = async_channel::unbounded::<usize>();
            let sender_for_signal = sender.clone();
            if let Some(subscription) = props.selected.subscribe(move |index| {
                let _ = sender_for_signal.try_send(index);
            }) {
                cx.spawn(async move |this, cx| {
                    while receiver.recv().await.is_ok() {
                        if this.update(cx, |_root, cx| cx.notify()).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                drop(sender);
                entry.insert(NavigationControl {
                    _subscription: Box::new(subscription),
                });
            } else {
                drop(sender);
            }
        }
        let Some(requested_index) = props.selected.try_get() else {
            return div()
                .child("[Tabs: selected-page signal is no longer alive]")
                .into_any_element();
        };
        let selected_index = requested_index.min(page_count - 1);
        // Use the pinned Kit tab primitive rather than a row of independent
        // buttons: it owns the roving tab stop and Left/Right/Home/End keys.
        let selected_signal = props.selected;
        let mut tab_bar = TabBar::new(stable_id("tab-list", path))
            .selected_index(selected_index)
            .on_click(move |index, _, _| {
                selected_signal.set_if_alive(*index);
            });
        tab_bar = match props.variant {
            TabsVariant::Default => tab_bar,
            TabsVariant::Underline => tab_bar.underline(),
            TabsVariant::Pill => tab_bar.pill(),
            TabsVariant::Outline => tab_bar.outline(),
            TabsVariant::Segmented => tab_bar.segmented(),
        };
        for label in props.labels.iter().take(page_count) {
            tab_bar = tab_bar.child(Tab::new().label(label.clone()));
        }
        let page = &block.children()[selected_index];
        let mut page_path = path.clone();
        page_path.push(page.key().unwrap_or(0x5441_5000 + selected_index as u64));
        let panel = div()
            .id(stable_id("tab-panel", path))
            .role(Role::TabPanel)
            .aria_label(format!("{} tab content", props.labels[selected_index]))
            .child(self.render_node(page, &page_path, window, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(props.gap))
            .w_full()
            .child(tab_bar)
            .child(panel)
            .into_any_element()
    }

    fn render_viewport(
        &mut self,
        block: &Block,
        path: &NodePath,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(props) = block.payload::<Viewport3DProps>() else {
            return div()
                .child("[Viewport3D: invalid payload]")
                .into_any_element();
        };

        if let Some(stream) = props.frame_stream.clone()
            && !self.viewport_controls.contains_key(path)
        {
            let (sender, receiver) = async_channel::bounded::<()>(1);
            let sender_for_listener = sender.clone();
            let subscription = stream.subscribe(Arc::new(move || {
                // A capacity-one wakeup channel intentionally coalesces
                // bursts; the consumer always fetches the newest frame.
                let _ = sender_for_listener.try_send(());
            }));

            if let Some((_, image)) = stream.latest_render_image() {
                self.viewport_images.insert(path.clone(), image);
            }

            let stream_for_task = stream.clone();
            let path_for_task = path.clone();
            cx.spawn(async move |this, cx| {
                while receiver.recv().await.is_ok() {
                    let latest = stream_for_task.latest_render_image();
                    let path_for_update = path_for_task.clone();
                    if this
                        .update(cx, move |root, cx| {
                            if let Some((_, image)) = latest {
                                root.viewport_images.insert(path_for_update, image);
                            }
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();

            self.viewport_controls.insert(path.clone(), subscription);
            drop(sender);
        }

        let scale = props
            .instance_scale
            .and_then(|signal| signal.try_get())
            .unwrap_or(1.0);
        let frame = self.viewport_images.get(path).cloned();
        let mut viewport = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(10.0))
            .w(px(props.width))
            .h(px(props.height))
            .bg(rgba(0x111827ff))
            .border(px(1.0))
            .border_color(rgba(0x334155ff))
            .rounded(px(12.0))
            .text_color(to_gpui_color(ui_core::Color::rgb(229, 237, 247)));

        if let Some(interaction) = props.interaction.clone() {
            let down_orbit = interaction.clone();
            viewport = viewport.on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |_, event: &gpui_kit::MouseDownEvent, _, _| {
                    let position = ViewportPointerPosition {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    };
                    let _ = down_orbit.pointer_down(ViewportPointerButton::Middle, position);
                }),
            );

            let down_pan = interaction.clone();
            viewport = viewport.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |_, event: &gpui_kit::MouseDownEvent, _, _| {
                    let position = ViewportPointerPosition {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    };
                    let _ = down_pan.pointer_down(ViewportPointerButton::Right, position);
                }),
            );

            let down_pick = interaction.clone();
            viewport = viewport.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |_, event: &gpui_kit::MouseDownEvent, _, _| {
                    let position = ViewportPointerPosition {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    };
                    let _ = down_pick.pointer_down(ViewportPointerButton::Left, position);
                }),
            );

            let move_interaction = interaction.clone();
            let viewport_height = props.height;
            let camera_callback = props.on_camera_change.clone();
            viewport = viewport.on_mouse_move(cx.listener(
                move |_, event: &gpui_kit::MouseMoveEvent, _, cx| {
                    let position = ViewportPointerPosition {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    };
                    if move_interaction
                        .pointer_move(position, viewport_height)
                        .unwrap_or(false)
                    {
                        if let (Some(callback), Ok(camera)) =
                            (camera_callback.as_ref(), move_interaction.camera())
                        {
                            callback.invoke(camera);
                        }
                        cx.notify();
                    }
                },
            ));

            let up_orbit = interaction.clone();
            viewport = viewport.on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |_, event: &gpui_kit::MouseUpEvent, _, _| {
                    let position = ViewportPointerPosition {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    };
                    let _ = up_orbit.pointer_up(ViewportPointerButton::Middle, position);
                }),
            );

            let up_orbit_out = interaction.clone();
            viewport = viewport.on_mouse_up_out(
                MouseButton::Middle,
                cx.listener(move |_, _, _, _| {
                    let _ = up_orbit_out.pointer_cancel(ViewportPointerButton::Middle);
                }),
            );

            let up_pan = interaction.clone();
            viewport = viewport.on_mouse_up(
                MouseButton::Right,
                cx.listener(move |_, event: &gpui_kit::MouseUpEvent, _, _| {
                    let position = ViewportPointerPosition {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    };
                    let _ = up_pan.pointer_up(ViewportPointerButton::Right, position);
                }),
            );

            let up_pan_out = interaction.clone();
            viewport = viewport.on_mouse_up_out(
                MouseButton::Right,
                cx.listener(move |_, _, _, _| {
                    let _ = up_pan_out.pointer_cancel(ViewportPointerButton::Right);
                }),
            );

            let up_pick = interaction.clone();
            let pick_callback = props.on_pick_request.clone();
            viewport = viewport.on_mouse_up(
                MouseButton::Left,
                cx.listener(move |_, event: &gpui_kit::MouseUpEvent, _, _| {
                    let position = ViewportPointerPosition {
                        x: event.position.x.as_f32(),
                        y: event.position.y.as_f32(),
                    };
                    if let (Ok(Some(position)), Some(callback)) = (
                        up_pick.pointer_up(ViewportPointerButton::Left, position),
                        pick_callback.as_ref(),
                    ) {
                        callback.invoke(position);
                    }
                }),
            );

            let up_pick_out = interaction.clone();
            viewport = viewport.on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |_, _, _, _| {
                    let _ = up_pick_out.pointer_cancel(ViewportPointerButton::Left);
                }),
            );

            let scroll_interaction = interaction.clone();
            let scroll_camera_callback = props.on_camera_change.clone();
            viewport =
                viewport.on_scroll(cx.listener(move |_, event: &gpui_kit::ScrollEvent, _, cx| {
                    let delta = event.delta.pixel_delta(px(20.0));
                    if scroll_interaction.scroll(-delta.y.as_f32()).is_ok() {
                        if let (Some(callback), Ok(camera)) =
                            (scroll_camera_callback.as_ref(), scroll_interaction.camera())
                        {
                            callback.invoke(camera);
                        }
                        cx.notify();
                    }
                }));
        }

        if let Some(frame) = frame {
            viewport = viewport.child(gpui_kit::img(frame).w_full().h_full());
        } else if props.frame_stream.is_some() {
            viewport = viewport
                .child("Waiting for the first WGPU frame")
                .child(format!(
                    "Scene controller {} · requested instance scale {:.2}",
                    props.scene.id(),
                    scale
                ))
                .child("The current GPUI presentation path uses a CPU readback frame bridge.");
        } else {
            // This is deliberately honest: no geometry renderer or shared
            // GPUI/WGPU texture import path is connected by this stage.
            viewport = viewport
                .child("WGPU frame presenter is not connected")
                .child(format!(
                    "Scene controller {} · requested instance scale {:.2}",
                    props.scene.id(),
                    scale
                ))
                .child("Attach a ViewportFrameStream to present readback frames inside GPUI.");
        }

        viewport.into_any_element()
    }

    fn render_custom(
        &mut self,
        block: &Block,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match block.payload::<CustomProps>() {
            Some(props) => props.widget.render(window, cx),
            None => div().child("[Custom: invalid payload]").into_any_element(),
        }
    }

    fn render_container(
        &mut self,
        block: &Block,
        path: &NodePath,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.metrics
            .0
            .container_build_calls
            .fetch_add(1, Ordering::Relaxed);
        let layout = block.layout();
        let is_stack = matches!(layout.direction, LayoutDirection::Stack);
        let mut element = div().flex();
        element = match layout.direction {
            LayoutDirection::Row => element.flex_row(),
            LayoutDirection::Column => element.flex_col(),
            LayoutDirection::Stack => element.relative(),
        };
        if layout.gap > 0.0 && !is_stack {
            element = element.gap(px(layout.gap));
        }
        if layout.padding.top > 0.0 {
            element = element.pt(px(layout.padding.top));
        }
        if layout.padding.right > 0.0 {
            element = element.pr(px(layout.padding.right));
        }
        if layout.padding.bottom > 0.0 {
            element = element.pb(px(layout.padding.bottom));
        }
        if layout.padding.left > 0.0 {
            element = element.pl(px(layout.padding.left));
        }
        if layout.margin.top > 0.0 {
            element = element.mt(px(layout.margin.top));
        }
        if layout.margin.right > 0.0 {
            element = element.mr(px(layout.margin.right));
        }
        if layout.margin.bottom > 0.0 {
            element = element.mb(px(layout.margin.bottom));
        }
        if layout.margin.left > 0.0 {
            element = element.ml(px(layout.margin.left));
        }
        if !is_stack {
            element = match layout.align {
                ui_core::Alignment::Start => element.items_start(),
                ui_core::Alignment::Center => element.items_center(),
                ui_core::Alignment::End => element.items_end(),
                ui_core::Alignment::Stretch => element.items_stretch(),
                ui_core::Alignment::Baseline => element.items_baseline(),
            };
            element = match layout.justify {
                Justify::Start => element.justify_start(),
                Justify::Center => element.justify_center(),
                Justify::End => element.justify_end(),
                Justify::SpaceBetween => element.justify_between(),
                Justify::SpaceAround => element.justify_around(),
                Justify::SpaceEvenly => element.justify_evenly(),
            };
            if layout.wrap {
                element = element.flex_wrap();
            }
        }
        match layout.width {
            Dimension::Px(value) => element = element.w(px(value.max(0.0))),
            Dimension::Fill => element = element.w_full(),
            Dimension::Percent(value) => {
                element = element.w(relative(value.clamp(0.0, 100.0) / 100.0))
            }
            Dimension::Auto => {}
        }
        match layout.height {
            Dimension::Px(value) => element = element.h(px(value.max(0.0))),
            Dimension::Fill => element = element.h_full(),
            Dimension::Percent(value) => {
                element = element.h(relative(value.clamp(0.0, 100.0) / 100.0))
            }
            Dimension::Auto => {}
        }
        if let Some(value) = layout.min_width {
            element = element.min_w(px(value));
        }
        if let Some(value) = layout.max_width {
            element = element.max_w(px(value));
        }
        if let Some(value) = layout.min_height {
            element = element.min_h(px(value));
        }
        if let Some(value) = layout.max_height {
            element = element.max_h(px(value));
        }

        let style = block.style();
        if let Some(background) = style.background {
            element = element.bg(to_gpui_color(background));
        }
        if let Some(foreground) = style.foreground {
            element = element.text_color(to_gpui_color(foreground));
        }
        if style.radius > 0.0 {
            element = element.rounded(px(style.radius));
        }
        if style.border_width > 0.0 {
            element = element.border(px(style.border_width));
            if let Some(color) = style.border_color {
                element = element.border_color(to_gpui_color(color));
            }
        }
        if style.opacity < 1.0 {
            element = element.opacity(style.opacity);
        }

        for (index, child) in block.children().iter().enumerate() {
            let mut child_path = path.clone();
            child_path.push(child.key().unwrap_or(index as u64 + 1));
            let child_element = self.render_node(child, &child_path, window, cx);
            if is_stack {
                element = element.child(div().absolute().inset_0().child(child_element));
            } else {
                element = element.child(child_element);
            }
        }
        element.into_any_element()
    }
}

/// Retained toggle entity so a switch interaction repaints only its own leaf.
struct ToggleLeaf {
    id: SharedString,
    value: bool,
    model: ToggleValue,
    disabled: bool,
    callback: Option<ValueAction<bool>>,
    _subscription: Option<Box<dyn Send + Sync + 'static>>,
}

impl ToggleLeaf {
    fn new(props: ToggleProps, id: SharedString, cx: &mut Context<Self>) -> Self {
        let (sender, receiver) = async_channel::unbounded::<bool>();
        let sender_for_signal = sender.clone();
        let subscription = props.value.subscribe(move |value| {
            let _ = sender_for_signal.try_send(value);
        });
        cx.spawn(async move |this, cx| {
            while let Ok(value) = receiver.recv().await {
                if this
                    .update(cx, |leaf, cx| {
                        leaf.value = value;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        drop(sender);
        Self {
            id,
            value: props.value.current(),
            model: props.value,
            disabled: props.disabled,
            callback: props.on_change,
            _subscription: subscription,
        }
    }
}

impl Render for ToggleLeaf {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.weak_entity();
        let model = self.model.clone();
        let callback = self.callback.clone();
        KitSwitch::new(self.id.clone())
            .checked(self.value)
            .disabled(self.disabled)
            .on_change(move |next, _, app| {
                let signal_notified = model.update(*next);
                if let Some(callback) = &callback {
                    callback.invoke(*next);
                }
                if !signal_notified {
                    let _ = weak.update(app, |leaf, cx| {
                        leaf.value = *next;
                        cx.notify();
                    });
                }
            })
    }
}

/// Retained select entity with a compact popup-like option list.
struct SelectLeaf {
    id: SharedString,
    options: Vec<String>,
    selected: Option<usize>,
    placeholder: String,
    disabled: bool,
    open: bool,
    callback: Option<ValueAction<usize>>,
}

impl SelectLeaf {
    fn new(props: SelectProps, id: SharedString) -> Self {
        Self {
            id,
            options: props.options,
            selected: props.selected,
            placeholder: props.placeholder,
            disabled: props.disabled,
            open: false,
            callback: props.on_change,
        }
    }
}

impl Render for SelectLeaf {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_label = self
            .selected
            .and_then(|index| self.options.get(index).cloned())
            .unwrap_or_else(|| self.placeholder.clone());
        let weak = cx.weak_entity();
        let mut element = div().flex().flex_col().gap(px(4.0));
        let trigger = KitButton::new(self.id.clone())
            .label(selected_label)
            .disabled(self.disabled)
            .on_click(move |_, _, app| {
                let _ = weak.update(app, |leaf, cx| {
                    leaf.open = !leaf.open;
                    cx.notify();
                });
            });
        element = element.child(trigger);
        if self.open && !self.disabled {
            for (index, option) in self.options.iter().enumerate() {
                let weak = cx.weak_entity();
                let callback = self.callback.clone();
                let option = option.clone();
                let item = KitButton::new(format!("{}-option-{index}", self.id))
                    .label(option)
                    .on_click(move |_, _, app| {
                        if let Some(callback) = &callback {
                            callback.invoke(index);
                        }
                        let _ = weak.update(app, |leaf, cx| {
                            leaf.selected = Some(index);
                            leaf.open = false;
                            cx.notify();
                        });
                    });
                element = element.child(item);
            }
        }
        element
    }
}

impl Render for UiRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.metrics
            .0
            .root_render_calls
            .fetch_add(1, Ordering::Relaxed);
        let root = self.root.clone();
        let root_path = vec![root.key().unwrap_or(0)];
        self.render_node(&root, &root_path, window, cx)
    }
}

fn stable_id(prefix: &str, path: &[u64]) -> SharedString {
    let mut result = String::from("gpui-blocks-");
    result.push_str(prefix);
    for part in path {
        result.push('-');
        result.push_str(&part.to_string());
    }
    result.into()
}

fn to_gpui_color(color: ui_core::Color) -> gpui_kit::Hsla {
    let packed = u32::from_be_bytes([color.r, color.g, color.b, color.a]);
    rgba(packed).into()
}
