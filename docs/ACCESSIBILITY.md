# Accessibility

## Semantic model

`ui_core::Accessibility` stores renderer-independent semantics on a `Block`: role, label, description, selected and expanded state, numeric value bounds, text value, heading level, set position/size, and live-region setting. The GPUI adapter maps supported properties to GPUI Kit roles and ARIA-style properties.

Components provide semantics where implemented. Examples include status and alert roles, progress value text, image labels for avatars, separators, navigation breadcrumbs, and grouped labels for keyboard hints. `Tabs` renders through the Kit tab bar and uses a tab-panel role; the Kit component provides roving focus and Left/Right/Home/End navigation.

## Application guidance

- Give controls useful visible labels and descriptions.
- Use `Signal` state consistently so the rendered value and component state do not diverge.
- Set `AccessibilityRole` and label/value metadata on custom blocks when the renderer adapter can map it.
- Prefer GPUI Kit controls through the standard builders or `Custom` when native component semantics are needed.
- Do not rely on color alone for status or selection.

## Limits and verification

Accessibility metadata tests validate stored roles and values, and adapter code maps those properties into GPUI Kit elements. This audit has not run screen-reader tests, keyboard-only user testing, or platform accessibility tree inspection on Windows, macOS, or Linux. The viewport does not currently define toolkit-owned keyboard camera controls. Accessibility behavior also depends on the pinned GPUI Kit and platform adapter.

