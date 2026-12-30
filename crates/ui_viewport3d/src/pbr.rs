//! Physically-based material parameters and small CPU reference helpers.
//!
//! The renderer uses a metallic-roughness Cook–Torrance BRDF. Values are
//! renderer-independent so materials can be authored without a GPU device.

/// Metallic-roughness material factors used by the scene renderer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PbrMaterial {
    metallic: f32,
    roughness: f32,
    reflectance: f32,
    ambient_occlusion: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PbrMaterialError {
    NonFinite,
    OutOfRange,
}

impl std::fmt::Display for PbrMaterialError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonFinite => formatter.write_str("PBR factors must be finite"),
            Self::OutOfRange => {
                formatter.write_str("PBR factors must be in the normalized 0..=1 range")
            }
        }
    }
}

impl std::error::Error for PbrMaterialError {}

impl PbrMaterial {
    const fn new_unchecked(
        metallic: f32,
        roughness: f32,
        reflectance: f32,
        ambient_occlusion: f32,
    ) -> Self {
        Self {
            metallic,
            roughness,
            reflectance,
            ambient_occlusion,
        }
    }

    pub fn new(
        metallic: f32,
        roughness: f32,
        reflectance: f32,
        ambient_occlusion: f32,
    ) -> Result<Self, PbrMaterialError> {
        let values = [metallic, roughness, reflectance, ambient_occlusion];
        if values.iter().any(|value| !value.is_finite()) {
            return Err(PbrMaterialError::NonFinite);
        }
        if values.iter().any(|value| !(0.0..=1.0).contains(value)) {
            return Err(PbrMaterialError::OutOfRange);
        }
        Ok(Self::new_unchecked(
            metallic,
            roughness,
            reflectance,
            ambient_occlusion,
        ))
    }

    pub const fn metallic(self) -> f32 {
        self.metallic
    }
    pub const fn roughness(self) -> f32 {
        self.roughness
    }
    pub const fn reflectance(self) -> f32 {
        self.reflectance
    }
    pub const fn ambient_occlusion(self) -> f32 {
        self.ambient_occlusion
    }

    /// Components are ordered for the renderer's packed uniform vector.
    pub const fn to_array(self) -> [f32; 4] {
        [
            self.metallic,
            self.roughness,
            self.reflectance,
            self.ambient_occlusion,
        ]
    }
}

impl Default for PbrMaterial {
    fn default() -> Self {
        Self {
            metallic: 0.0,
            roughness: 0.55,
            reflectance: 0.5,
            ambient_occlusion: 1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PbrMaterial, PbrMaterialError};

    #[test]
    fn validates_and_packs_metallic_roughness_factors() {
        let material = PbrMaterial::new(0.8, 0.25, 0.5, 0.9).expect("valid material");
        assert_eq!(material.to_array(), [0.8, 0.25, 0.5, 0.9]);
        assert_eq!(
            PbrMaterial::new(1.1, 0.5, 0.5, 1.0),
            Err(PbrMaterialError::OutOfRange)
        );
        assert_eq!(
            PbrMaterial::new(f32::NAN, 0.5, 0.5, 1.0),
            Err(PbrMaterialError::NonFinite)
        );
    }
}
