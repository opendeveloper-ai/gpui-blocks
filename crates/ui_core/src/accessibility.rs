//! Renderer-neutral accessibility semantics for toolkit blocks.
//!
//! The model deliberately lives in `ui_core`: applications can annotate UI
//! without depending on GPUI, a platform accessibility API, or a specific
//! screen reader implementation.

/// Semantic role exposed to accessibility adapters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AccessibilityRole {
    #[default]
    Generic,
    Button,
    Link,
    Heading,
    Image,
    TextInput,
    Switch,
    Slider,
    ProgressBar,
    Status,
    Alert,
    Navigation,
    TabList,
    Tab,
    TabPanel,
    List,
    ListItem,
    Separator,
    Dialog,
    Toolbar,
    Group,
}

/// Announcement policy for content that changes while a view is mounted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LiveRegion {
    #[default]
    Off,
    Polite,
    Assertive,
}

/// Optional, renderer-independent accessibility metadata for a [`Block`](crate::Block).
///
/// Labels are concise names; descriptions provide context or instructions.
/// `value` is a human-readable value (for example, `"42 percent"`) rather
/// than a raw numeric representation. Set-specific metadata is one-based.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Accessibility {
    role: AccessibilityRole,
    label: Option<String>,
    description: Option<String>,
    value: Option<String>,
    numeric_value: Option<f64>,
    min_numeric_value: Option<f64>,
    max_numeric_value: Option<f64>,
    selected: Option<bool>,
    expanded: Option<bool>,
    checked: Option<bool>,
    required: Option<bool>,
    invalid: Option<bool>,
    heading_level: Option<u8>,
    position_in_set: Option<u32>,
    set_size: Option<u32>,
    live_region: LiveRegion,
}

impl Accessibility {
    pub fn new(role: AccessibilityRole) -> Self {
        Self {
            role,
            ..Self::default()
        }
    }

    pub fn role(&self) -> AccessibilityRole {
        self.role
    }
    pub fn label_text(&self) -> Option<&str> {
        self.label.as_deref()
    }
    pub fn description_text(&self) -> Option<&str> {
        self.description.as_deref()
    }
    pub fn value_text(&self) -> Option<&str> {
        self.value.as_deref()
    }
    pub fn numeric_value(&self) -> Option<f64> {
        self.numeric_value
    }
    pub fn min_numeric_value(&self) -> Option<f64> {
        self.min_numeric_value
    }
    pub fn max_numeric_value(&self) -> Option<f64> {
        self.max_numeric_value
    }
    pub fn selected_state(&self) -> Option<bool> {
        self.selected
    }
    pub fn expanded_state(&self) -> Option<bool> {
        self.expanded
    }
    pub fn checked_state(&self) -> Option<bool> {
        self.checked
    }
    pub fn required_state(&self) -> Option<bool> {
        self.required
    }
    pub fn invalid_state(&self) -> Option<bool> {
        self.invalid
    }
    pub fn heading_level_value(&self) -> Option<u8> {
        self.heading_level
    }
    pub fn position_in_set_value(&self) -> Option<u32> {
        self.position_in_set
    }
    pub fn set_size_value(&self) -> Option<u32> {
        self.set_size
    }
    pub fn live_region_value(&self) -> LiveRegion {
        self.live_region
    }

    pub fn label(mut self, value: impl Into<String>) -> Self {
        self.label = clean_text(value.into());
        self
    }
    pub fn description(mut self, value: impl Into<String>) -> Self {
        self.description = clean_text(value.into());
        self
    }
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = clean_text(value.into());
        self
    }
    pub fn with_numeric_value(mut self, value: f64) -> Self {
        self.numeric_value = value.is_finite().then_some(value);
        self
    }
    pub fn numeric_range(mut self, minimum: f64, maximum: f64) -> Self {
        if minimum.is_finite() && maximum.is_finite() && minimum <= maximum {
            self.min_numeric_value = Some(minimum);
            self.max_numeric_value = Some(maximum);
        }
        self
    }
    pub fn selected(mut self, value: bool) -> Self {
        self.selected = Some(value);
        self
    }
    pub fn expanded(mut self, value: bool) -> Self {
        self.expanded = Some(value);
        self
    }
    pub fn checked(mut self, value: bool) -> Self {
        self.checked = Some(value);
        self
    }
    pub fn required(mut self, value: bool) -> Self {
        self.required = Some(value);
        self
    }
    pub fn invalid(mut self, value: bool) -> Self {
        self.invalid = Some(value);
        self
    }
    pub fn heading_level(mut self, value: u8) -> Self {
        self.heading_level = Some(value.clamp(1, 6));
        self
    }
    pub fn position_in_set(mut self, value: u32) -> Self {
        self.position_in_set = (value > 0).then_some(value);
        self
    }
    pub fn set_size(mut self, value: u32) -> Self {
        self.set_size = (value > 0).then_some(value);
        self
    }
    pub fn live_region(mut self, value: LiveRegion) -> Self {
        self.live_region = value;
        self
    }
}

fn clean_text(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(1024).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::{Accessibility, AccessibilityRole, LiveRegion};

    #[test]
    fn accessibility_metadata_normalizes_strings_and_bounds_heading_levels() {
        let semantics = Accessibility::new(AccessibilityRole::Heading)
            .label("  Main heading  ")
            .description("  ")
            .heading_level(9)
            .position_in_set(0)
            .set_size(4);
        assert_eq!(semantics.label_text(), Some("Main heading"));
        assert_eq!(semantics.description_text(), None);
        assert_eq!(semantics.heading_level_value(), Some(6));
        assert_eq!(semantics.position_in_set_value(), None);
        assert_eq!(semantics.set_size_value(), Some(4));
    }

    #[test]
    fn live_region_defaults_to_off_and_is_configurable() {
        let semantics =
            Accessibility::new(AccessibilityRole::Status).live_region(LiveRegion::Polite);
        assert_eq!(semantics.live_region_value(), LiveRegion::Polite);
    }
}
