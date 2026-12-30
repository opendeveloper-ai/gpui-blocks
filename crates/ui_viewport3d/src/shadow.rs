//! Directional shadow-map configuration and stable light-space fitting.

use crate::{Camera, DirectionalLight, Mat4, SceneRenderItem, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowMapSettings {
    pub enabled: bool,
    pub resolution: u32,
    pub depth_bias: f32,
    pub pcf_radius: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowSettingsError {
    InvalidResolution,
    InvalidFilterRadius,
    InvalidBias,
}

impl std::fmt::Display for ShadowSettingsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidResolution => formatter
                .write_str("shadow-map resolution must be a power of two between 256 and 4096"),
            Self::InvalidFilterRadius => {
                formatter.write_str("shadow PCF radius must not exceed 3 texels")
            }
            Self::InvalidBias => {
                formatter.write_str("shadow depth bias must be finite and within 0..=0.05")
            }
        }
    }
}

impl std::error::Error for ShadowSettingsError {}

impl ShadowMapSettings {
    pub fn new(
        enabled: bool,
        resolution: u32,
        depth_bias: f32,
        pcf_radius: u32,
    ) -> Result<Self, ShadowSettingsError> {
        let settings = Self {
            enabled,
            resolution,
            depth_bias,
            pcf_radius,
        };
        settings.validate()?;
        Ok(settings)
    }

    pub fn validate(self) -> Result<(), ShadowSettingsError> {
        if !(256..=4096).contains(&self.resolution) || !self.resolution.is_power_of_two() {
            return Err(ShadowSettingsError::InvalidResolution);
        }
        if self.pcf_radius > 3 {
            return Err(ShadowSettingsError::InvalidFilterRadius);
        }
        if !self.depth_bias.is_finite() || !(0.0..=0.05).contains(&self.depth_bias) {
            return Err(ShadowSettingsError::InvalidBias);
        }
        Ok(())
    }
}

impl Default for ShadowMapSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            resolution: 1024,
            depth_bias: 0.002,
            pcf_radius: 1,
        }
    }
}

/// Fit an orthographic directional-light camera around the supplied scene bounds.
pub fn directional_shadow_matrix(
    items: &[SceneRenderItem],
    light: DirectionalLight,
) -> Option<Mat4> {
    if items.is_empty()
        || items.iter().any(|item| {
            !item.world_bounds.center.is_finite()
                || !item.world_bounds.radius.is_finite()
                || item.world_bounds.radius < 0.0
        })
    {
        return None;
    }
    let min = items.iter().fold(
        Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY),
        |value, item| {
            let radius = item.world_bounds.radius;
            Vec3::new(
                value.x.min(item.world_bounds.center.x - radius),
                value.y.min(item.world_bounds.center.y - radius),
                value.z.min(item.world_bounds.center.z - radius),
            )
        },
    );
    let max = items.iter().fold(
        Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY),
        |value, item| {
            let radius = item.world_bounds.radius;
            Vec3::new(
                value.x.max(item.world_bounds.center.x + radius),
                value.y.max(item.world_bounds.center.y + radius),
                value.z.max(item.world_bounds.center.z + radius),
            )
        },
    );
    let center = (min + max) * 0.5;
    let radius = (max - min).length().max(1.0);
    let direction = light.direction.normalized()?;
    let position = center - direction * (radius * 2.5);
    let up = if direction.dot(Vec3::Y).abs() > 0.96 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    let camera =
        Camera::orthographic(position, center, up, radius * 2.0, 0.05, radius * 5.5).ok()?;
    camera.view_projection(1.0).ok()
}

#[cfg(test)]
mod tests {
    use super::{ShadowMapSettings, ShadowSettingsError, directional_shadow_matrix};
    use crate::{Mesh, Scene, SceneNode};
    use std::sync::Arc;

    #[test]
    fn directional_light_projection_fits_scene_bounds() {
        let mut node = SceneNode::new("shadow caster").expect("node");
        node.set_mesh(
            Some(Arc::new(Mesh::cube([1.0; 4]).expect("cube"))),
            crate::Material::default(),
        );
        let mut scene = Scene::new();
        scene.add_root(node).expect("root");
        let items = scene.render_items().expect("items");
        let matrix =
            directional_shadow_matrix(&items, scene.directional_light()).expect("light matrix");
        assert!(matrix.0.iter().all(|component| component.is_finite()));
    }

    #[test]
    fn shadow_settings_enforce_resource_and_filter_limits() {
        assert!(ShadowMapSettings::new(true, 2048, 0.002, 2).is_ok());
        assert_eq!(
            ShadowMapSettings::new(true, 1000, 0.002, 2),
            Err(ShadowSettingsError::InvalidResolution)
        );
        assert_eq!(
            ShadowMapSettings::new(true, 1024, 0.002, 4),
            Err(ShadowSettingsError::InvalidFilterRadius)
        );
        assert_eq!(
            ShadowMapSettings::new(true, 1024, f32::NAN, 1),
            Err(ShadowSettingsError::InvalidBias)
        );
    }
}
