//! Configurable post-processing settings for the viewport's fullscreen pass.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToneMapping {
    #[default]
    None,
    Reinhard,
    Aces,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostProcessSettings {
    pub enabled: bool,
    pub exposure: f32,
    pub contrast: f32,
    pub tone_mapping: ToneMapping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostProcessError {
    NonFinite,
    OutOfRange,
}

impl std::fmt::Display for PostProcessError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NonFinite => formatter.write_str("post-process settings must be finite"),
            Self::OutOfRange => formatter
                .write_str("post-process exposure or contrast is outside its supported range"),
        }
    }
}

impl std::error::Error for PostProcessError {}

impl PostProcessSettings {
    pub fn new(
        enabled: bool,
        exposure: f32,
        contrast: f32,
        tone_mapping: ToneMapping,
    ) -> Result<Self, PostProcessError> {
        let settings = Self {
            enabled,
            exposure,
            contrast,
            tone_mapping,
        };
        settings.validate()?;
        Ok(settings)
    }

    pub fn validate(self) -> Result<(), PostProcessError> {
        if !self.exposure.is_finite() || !self.contrast.is_finite() {
            return Err(PostProcessError::NonFinite);
        }
        if !(0.0..=16.0).contains(&self.exposure) || !(0.0..=4.0).contains(&self.contrast) {
            return Err(PostProcessError::OutOfRange);
        }
        Ok(())
    }

    pub const fn shader_mode(self) -> u32 {
        match self.tone_mapping {
            ToneMapping::None => 0,
            ToneMapping::Reinhard => 1,
            ToneMapping::Aces => 2,
        }
    }
}

impl Default for PostProcessSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            exposure: 1.0,
            contrast: 1.0,
            tone_mapping: ToneMapping::Aces,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{PostProcessError, PostProcessSettings, ToneMapping};

    #[test]
    fn settings_validate_and_encode_tone_mapping() {
        let settings =
            PostProcessSettings::new(true, 1.25, 1.1, ToneMapping::Aces).expect("valid settings");
        assert_eq!(settings.shader_mode(), 2);
        assert_eq!(
            PostProcessSettings::new(true, f32::INFINITY, 1.0, ToneMapping::None),
            Err(PostProcessError::NonFinite)
        );
        assert_eq!(
            PostProcessSettings::new(true, 20.0, 1.0, ToneMapping::None),
            Err(PostProcessError::OutOfRange)
        );
    }
}
