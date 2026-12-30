#![forbid(unsafe_code)]

//! Attribute macro for Rust-native named-argument widget declarations.
//!
//! A widget declaration uses ordinary Rust struct-expression syntax:
//!
//! ```ignore
//! #[widget]
//! fn view() -> Block {
//!     Row {
//!         gap: 12.0,
//!         children: [Text { value: "Hello" }],
//!     }
//! }
//! ```
//!
//! The macro rewrites recognized widget expressions into typed builder chains.
//! This deliberately uses valid Rust syntax rather than a custom argument
//! grammar such as `Row(gap: 12)`, which is not accepted by rustfmt or the Rust
//! parser.

use proc_macro::TokenStream;
use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{ToTokens, quote_spanned};
use std::collections::HashSet;
use syn::spanned::Spanned;
use syn::visit_mut::{self, VisitMut};
use syn::{Expr, ExprStruct, ItemFn, Member};

/// Marks a Rust function as a widget builder function and rewrites named widget
/// struct expressions in its body into typed builder calls.
///
/// Recognized expressions such as `Row { gap: 12.0, children: [...] }` become
/// `Row::builder().gap(12.0).children([...]).build()`.
#[proc_macro_attribute]
pub fn widget(attribute: TokenStream, item: TokenStream) -> TokenStream {
    if !attribute.is_empty() {
        let span = TokenStream2::from(attribute)
            .into_iter()
            .next()
            .map(|token| token.span())
            .unwrap_or_else(Span::call_site);
        return compile_error_tokens(span, "#[widget] does not accept attribute arguments").into();
    }

    let mut function = match syn::parse::<ItemFn>(item) {
        Ok(function) => function,
        Err(error) => return error.to_compile_error().into(),
    };

    let mut transformer = WidgetTransformer;
    transformer.visit_item_fn_mut(&mut function);

    function.into_token_stream().into()
}

/// Recursively rewrites widget struct expressions after their child
/// expressions have been visited. Existing expressions retain their original
/// spans; generated builder calls receive the span of the field that caused
/// each call to be generated.
struct WidgetTransformer;

impl VisitMut for WidgetTransformer {
    fn visit_expr_mut(&mut self, expression: &mut Expr) {
        visit_mut::visit_expr_mut(self, expression);

        let Expr::Struct(widget_expression) = expression else {
            return;
        };

        let Some(widget_name) = widget_expression
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string())
        else {
            return;
        };

        if allowed_fields(&widget_name).is_none() {
            return;
        }

        match rewrite_widget_expression(widget_expression, &widget_name) {
            Ok(tokens) => match syn::parse2::<Expr>(tokens) {
                Ok(rewritten) => *expression = rewritten,
                Err(error) => {
                    *expression = compile_error_expression(
                        error.span(),
                        "internal error while expanding widget builder expression",
                    );
                }
            },
            Err((span, message)) => {
                *expression = compile_error_expression(span, &message);
            }
        }
    }
}

fn rewrite_widget_expression(
    widget: &ExprStruct,
    widget_name: &str,
) -> Result<TokenStream2, (Span, String)> {
    let allowed = allowed_fields(widget_name)
        .expect("rewrite_widget_expression only receives recognized widgets");

    if let Some(rest) = &widget.rest {
        return Err((
            rest.span(),
            format!(
                "`{widget_name}` does not support struct update syntax; omit `..Default::default()` and specify only the fields you need"
            ),
        ));
    }

    let mut seen = HashSet::with_capacity(widget.fields.len());
    let path = &widget.path;
    let path_span = path.span();
    let attributes = &widget.attrs;

    // Preserve the user's original widget path, so `design::Row { ... }`
    // expands to `design::Row::builder()` and aliases work naturally.
    let mut builder = quote_spanned! {path_span=> #path::builder()};

    for field in &widget.fields {
        let Member::Named(field_name) = &field.member else {
            return Err((
                field.member.span(),
                format!("`{widget_name}` requires named fields"),
            ));
        };

        let field_name_text = field_name.to_string();
        let normalized_name = field_name_text.trim_start_matches("r#");

        if !seen.insert(normalized_name.to_owned()) {
            return Err((
                field.member.span(),
                format!("duplicate `{normalized_name}` field in `{widget_name}`"),
            ));
        }

        if !allowed.contains(&normalized_name) {
            let allowed_list = allowed.join(", ");
            return Err((
                field.member.span(),
                format!(
                    "unknown field `{normalized_name}` for `{widget_name}`; supported fields: {allowed_list}"
                ),
            ));
        }

        let value = &field.expr;
        let value_span = value.span();
        let value_tokens = if converts_to_string(widget_name, normalized_name) {
            // An explicit target type makes this conversion deterministic and
            // avoids ambiguous `.into()` inference in generic builder methods.
            quote_spanned! {value_span=>
                ::core::convert::Into::<::std::string::String>::into(#value)
            }
        } else {
            quote_spanned! {value_span=> #value}
        };

        let member = &field.member;
        let field_span = field.span();

        // Each generated field method call carries that source field's span.
        // The interpolated expression retains its own token-level spans,
        // including all closure parameters and closure-body expressions.
        builder = quote_spanned! {field_span=>
            (#builder).#member(#value_tokens)
        };
    }

    // Keep outer attributes on the final expression. The build call itself is
    // associated with the widget path, while each field call above has its own
    // distinct field span.
    Ok(quote_spanned! {path_span=>
        #(#attributes)*
        (#builder).build()
    })
}

fn compile_error_expression(span: Span, message: &str) -> Expr {
    let tokens = compile_error_tokens(span, message);
    syn::parse2(tokens.clone()).unwrap_or(Expr::Verbatim(tokens))
}

fn compile_error_tokens(span: Span, message: &str) -> TokenStream2 {
    let message = syn::LitStr::new(message, span);
    quote_spanned! {span=>
        {
            compile_error!(#message);
            ::core::unreachable!()
        }
    }
}

fn converts_to_string(widget: &str, field: &str) -> bool {
    matches!(
        (widget, field),
        ("Button", "label")
            | ("Input", "placeholder")
            | ("Modal", "title")
            | ("Select", "placeholder")
            | ("Toolbar", "title")
            | ("InspectorPanel", "title")
            | ("Badge", "label")
            | ("Alert", "title")
            | ("Alert", "message")
            | ("Avatar", "name")
            | ("Avatar", "initials")
            | ("Progress", "label")
            | ("EmptyState", "title")
            | ("EmptyState", "description")
            | ("EmptyState", "action_label")
            | ("MetricCard", "label")
            | ("MetricCard", "value")
            | ("MetricCard", "detail")
    )
}

fn allowed_fields(widget: &str) -> Option<&'static [&'static str]> {
    const CONTAINER: &[&str] = &[
        "children",
        "gap",
        "padding",
        "margin",
        "width",
        "height",
        "min_width",
        "max_width",
        "min_height",
        "max_height",
        "align",
        "justify",
        "wrap",
        "background",
        "foreground",
        "border_color",
        "border_width",
        "radius",
        "opacity",
        "key",
    ];
    const CARD: &[&str] = &[
        "children",
        "gap",
        "padding",
        "width",
        "height",
        "background",
        "foreground",
        "border_color",
        "border_width",
        "radius",
        "opacity",
        "key",
    ];
    const TEXT: &[&str] = &["value", "color", "size", "weight", "key"];
    const BUTTON: &[&str] = &["label", "variant", "on_press", "disabled", "key"];
    const INPUT: &[&str] = &["value", "placeholder", "on_change", "disabled", "key"];
    const TOGGLE: &[&str] = &["value", "on_change", "disabled", "key"];
    const SLIDER: &[&str] = &[
        "value",
        "min",
        "max",
        "step",
        "on_change",
        "disabled",
        "key",
    ];
    const SELECT: &[&str] = &[
        "value",
        "options",
        "placeholder",
        "on_change",
        "disabled",
        "key",
    ];
    const MODAL: &[&str] = &["open", "title", "children", "on_close", "key"];
    const VIEWPORT_3D: &[&str] = &[
        "scene",
        "instance_scale",
        "interaction",
        "on_camera_change",
        "on_pick_request",
        "width",
        "height",
        "key",
    ];
    const CUSTOM: &[&str] = &["widget", "props", "key"];
    const INSPECTOR_PANEL: &[&str] = &["title", "children", "width", "key"];
    const TOOLBAR: &[&str] = &["title", "children", "gap", "key"];
    const SPLIT_WORKSPACE: &[&str] = &["left", "right", "ratio", "key"];
    const SCENE_HIERARCHY: &[&str] = &["scene", "selected", "on_select", "key"];
    const BADGE: &[&str] = &["label", "tone", "size", "key"];
    const ALERT: &[&str] = &[
        "title",
        "message",
        "tone",
        "dismissible",
        "on_dismiss",
        "key",
    ];
    const PROGRESS: &[&str] = &["label", "value", "show_value", "key"];
    const SKELETON: &[&str] = &["width", "height", "radius", "key"];
    const AVATAR: &[&str] = &["name", "initials", "size", "key"];
    const SEPARATOR: &[&str] = &["orientation", "thickness", "key"];
    const KBD: &[&str] = &["keycap", "key"];
    const BREADCRUMBS: &[&str] = &["item", "on_navigate", "key"];
    const EMPTY_STATE: &[&str] = &["title", "description", "action_label", "on_action", "key"];
    const METRIC_CARD: &[&str] = &["label", "value", "detail", "tone", "key"];

    match widget {
        "Row" | "Column" | "Stack" => Some(CONTAINER),
        "Card" => Some(CARD),
        "Text" => Some(TEXT),
        "Button" => Some(BUTTON),
        "Input" => Some(INPUT),
        "Toggle" => Some(TOGGLE),
        "Slider" => Some(SLIDER),
        "Select" => Some(SELECT),
        "Modal" => Some(MODAL),
        "Viewport3D" => Some(VIEWPORT_3D),
        "Custom" => Some(CUSTOM),
        "InspectorPanel" => Some(INSPECTOR_PANEL),
        "Toolbar" => Some(TOOLBAR),
        "SplitWorkspace" => Some(SPLIT_WORKSPACE),
        "SceneHierarchy" => Some(SCENE_HIERARCHY),
        "Badge" => Some(BADGE),
        "Alert" => Some(ALERT),
        "Progress" => Some(PROGRESS),
        "Skeleton" => Some(SKELETON),
        "Avatar" => Some(AVATAR),
        "Separator" => Some(SEPARATOR),
        "Kbd" => Some(KBD),
        "Breadcrumbs" => Some(BREADCRUMBS),
        "EmptyState" => Some(EMPTY_STATE),
        "MetricCard" => Some(METRIC_CARD),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::WidgetTransformer;
    use quote::ToTokens;
    use syn::ItemFn;
    use syn::visit_mut::VisitMut;

    fn expand(source: &str) -> String {
        let mut function =
            syn::parse_str::<ItemFn>(source).expect("test fixture must be valid Rust syntax");
        WidgetTransformer.visit_item_fn_mut(&mut function);
        function.into_token_stream().to_string()
    }

    #[test]
    fn rewrites_nested_named_widgets_and_children_arrays() {
        let expanded = expand(
            r#"
            fn view() -> Block {
                Row {
                    gap: 12.0,
                    children: [
                        Column {
                            width: 260.0,
                            children: [Text { value: "hello" }],
                        },
                    ],
                }
            }
            "#,
        );

        assert!(expanded.contains("Row :: builder"));
        assert!(expanded.contains("Column :: builder"));
        assert!(expanded.contains("Text :: builder"));
        assert!(expanded.contains(". gap (12.0)"));
        assert!(expanded.contains(". children (["));
    }

    #[test]
    fn preserves_closure_expressions_and_converts_string_fields() {
        let expanded = expand(
            r#"
            fn view() -> Block {
                Button {
                    label: "Reset Camera",
                    on_press: move || selected.set_if_alive(Some(7)),
                }
            }
            "#,
        );

        assert!(expanded.contains("Into :: < :: std :: string :: String > :: into"));
        assert!(expanded.contains("move | | selected . set_if_alive"));
    }

    #[test]
    fn viewport3d_macro_accepts_stage_nine_interaction_fields() {
        let expanded = expand(
            r#"
            fn view(
                scene: SceneHandle,
                interaction: ViewportInteractionHandle,
            ) -> Block {
                Viewport3D {
                    scene,
                    interaction,
                    on_camera_change: move |_| {},
                    on_pick_request: move |_| {},
                }
            }
            "#,
        );

        assert!(!expanded.contains("compile_error !"));
        assert!(expanded.contains(". interaction (interaction)"));
        assert!(expanded.contains(". on_camera_change"));
        assert!(expanded.contains(". on_pick_request"));
    }

    #[test]
    fn unknown_field_becomes_a_compile_error_at_the_field() {
        let expanded = expand(
            r#"
            fn view() -> Block {
                Row { gapp: 12.0 }
            }
            "#,
        );

        assert!(expanded.contains("compile_error !"));
        assert!(expanded.contains("unknown field `gapp` for `Row`"));
    }

    #[test]
    fn duplicate_field_becomes_a_compile_error() {
        let expanded = expand(
            r#"
            fn view() -> Block {
                Row { gap: 1.0, gap: 2.0 }
            }
            "#,
        );

        assert!(expanded.contains("duplicate `gap` field in `Row`"));
    }

    #[test]
    fn viewport_rejects_the_unconnected_pick_callback() {
        let expanded = expand(
            r#"
            fn view() -> Block {
                Viewport3D { on_pick: move |_| {} }
            }
            "#,
        );

        assert!(expanded.contains("compile_error !"));
        assert!(expanded.contains("unknown field `on_pick` for `Viewport3D`"));
    }

    #[test]
    fn rejects_struct_update_syntax() {
        let expanded = expand(
            r#"
            fn view() -> Block {
                Row { gap: 1.0, ..Default::default() }
            }
            "#,
        );

        assert!(expanded.contains("does not support struct update syntax"));
    }

    #[test]
    fn leaves_unrecognized_struct_expressions_untouched() {
        let expanded = expand(
            r#"
            fn view() -> Block {
                SomeOtherType { value: 9 }
            }
            "#,
        );

        assert!(expanded.contains("SomeOtherType { value : 9 }"));
        assert!(!expanded.contains("SomeOtherType :: builder"));
    }

    #[test]
    fn shorthand_fields_are_accepted() {
        let expanded = expand(
            r#"
            fn view() -> Block {
                Row { gap, children }
            }
            "#,
        );

        assert!(expanded.contains(". gap (gap)"));
        assert!(expanded.contains(". children (children)"));
    }

    #[test]
    fn positional_named_argument_call_is_not_valid_rust() {
        let result = syn::parse_str::<ItemFn>("fn view() { Row(gap: 12.0) }");
        assert!(result.is_err());
    }

    #[test]
    fn recognizes_phase11_component_builders() {
        let expanded = expand(
            r#"
            fn view() -> Block {
                Column {
                    children: [
                        Badge { label: "Ready", tone: BadgeTone::Success },
                        Alert { title: "Heads up", message: "Saved", dismissible: false },
                        Progress { label: "Upload", value: 40.0, show_value: true },
                        Skeleton { width: 120.0, height: 12.0 },
                        Avatar { name: "Ada Lovelace", size: 40.0 },
                        Separator { thickness: 2.0 },
                        Kbd { keycap: "Ctrl" },
                        Breadcrumbs { item: "Workspace" },
                        EmptyState { title: "Nothing here", description: "Add a resource", action_label: "Create", on_action: || {} },
                        MetricCard { label: "FPS", value: "120", detail: "Stable" },
                    ],
                }
            }
            "#,
        );
        assert!(expanded.contains("Badge :: builder"));
        assert!(expanded.contains("Alert :: builder"));
        assert!(expanded.contains("Breadcrumbs :: builder"));
        assert!(expanded.contains("EmptyState :: builder"));
        assert!(expanded.contains("MetricCard :: builder"));
    }
}
