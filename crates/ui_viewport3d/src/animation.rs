//! Deterministic keyframe animation for scene-node transforms.

use crate::{Scene, SceneError, SceneNodeId, Transform, Vec3};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Interpolation {
    Step,
    #[default]
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformKeyframe {
    pub time_seconds: f32,
    pub transform: Transform,
}

impl TransformKeyframe {
    pub fn new(time_seconds: f32, transform: Transform) -> Result<Self, AnimationError> {
        if !time_seconds.is_finite() || time_seconds < 0.0 {
            return Err(AnimationError::InvalidTime);
        }
        transform.validate().map_err(AnimationError::Scene)?;
        Ok(Self {
            time_seconds,
            transform,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TransformTrack {
    target: SceneNodeId,
    interpolation: Interpolation,
    keyframes: Vec<TransformKeyframe>,
}

impl TransformTrack {
    pub fn new(
        target: SceneNodeId,
        interpolation: Interpolation,
        keyframes: Vec<TransformKeyframe>,
    ) -> Result<Self, AnimationError> {
        if keyframes.is_empty() {
            return Err(AnimationError::EmptyTrack);
        }
        for keyframe in &keyframes {
            if !keyframe.time_seconds.is_finite() || keyframe.time_seconds < 0.0 {
                return Err(AnimationError::InvalidTime);
            }
            keyframe
                .transform
                .validate()
                .map_err(AnimationError::Scene)?;
        }
        if keyframes
            .windows(2)
            .any(|pair| pair[0].time_seconds >= pair[1].time_seconds)
        {
            return Err(AnimationError::UnorderedKeyframes);
        }
        Ok(Self {
            target,
            interpolation,
            keyframes,
        })
    }

    pub const fn target(&self) -> SceneNodeId {
        self.target
    }
    pub fn keyframes(&self) -> &[TransformKeyframe] {
        &self.keyframes
    }

    pub fn sample(&self, time_seconds: f32) -> Transform {
        let time = time_seconds.max(0.0);
        if time <= self.keyframes[0].time_seconds {
            return self.keyframes[0].transform;
        }
        let Some(last) = self.keyframes.last() else {
            return Transform::IDENTITY;
        };
        if time >= last.time_seconds {
            return last.transform;
        }
        let upper = self
            .keyframes
            .partition_point(|keyframe| keyframe.time_seconds < time);
        let left = self.keyframes[upper - 1];
        let right = self.keyframes[upper];
        if self.interpolation == Interpolation::Step {
            return left.transform;
        }
        let amount = (time - left.time_seconds) / (right.time_seconds - left.time_seconds);
        interpolate_transform(left.transform, right.transform, amount)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationClip {
    name: String,
    duration_seconds: f32,
    tracks: Vec<TransformTrack>,
}

impl AnimationClip {
    pub fn new(
        name: impl Into<String>,
        duration_seconds: f32,
        tracks: Vec<TransformTrack>,
    ) -> Result<Self, AnimationError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(AnimationError::EmptyName);
        }
        if !duration_seconds.is_finite() || duration_seconds <= 0.0 {
            return Err(AnimationError::InvalidDuration);
        }
        if tracks.iter().any(|track| {
            track
                .keyframes
                .last()
                .is_some_and(|key| key.time_seconds > duration_seconds)
        }) {
            return Err(AnimationError::KeyframeAfterDuration);
        }
        Ok(Self {
            name,
            duration_seconds,
            tracks,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }
    pub const fn duration_seconds(&self) -> f32 {
        self.duration_seconds
    }
    pub fn tracks(&self) -> &[TransformTrack] {
        &self.tracks
    }

    pub fn apply(&self, scene: &mut Scene, time_seconds: f32) -> Result<(), AnimationError> {
        if !time_seconds.is_finite() {
            return Err(AnimationError::InvalidTime);
        }
        let time = time_seconds.clamp(0.0, self.duration_seconds);
        for track in &self.tracks {
            scene
                .set_node_transform(track.target, track.sample(time))
                .map_err(AnimationError::Scene)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Clone, Debug)]
pub struct AnimationPlayer {
    clip: AnimationClip,
    time_seconds: f32,
    playback_rate: f32,
    looping: bool,
    state: PlaybackState,
}

impl AnimationPlayer {
    pub fn new(clip: AnimationClip) -> Self {
        Self {
            clip,
            time_seconds: 0.0,
            playback_rate: 1.0,
            looping: true,
            state: PlaybackState::Stopped,
        }
    }
    pub const fn state(&self) -> PlaybackState {
        self.state
    }
    pub const fn time_seconds(&self) -> f32 {
        self.time_seconds
    }
    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }
    pub fn set_playback_rate(&mut self, rate: f32) -> Result<(), AnimationError> {
        if !rate.is_finite() || rate.abs() > 8.0 {
            return Err(AnimationError::InvalidPlaybackRate);
        }
        self.playback_rate = rate;
        Ok(())
    }
    pub fn play(&mut self) {
        self.state = PlaybackState::Playing;
    }
    pub fn pause(&mut self) {
        if self.state == PlaybackState::Playing {
            self.state = PlaybackState::Paused;
        }
    }
    pub fn stop(&mut self) {
        self.time_seconds = 0.0;
        self.state = PlaybackState::Stopped;
    }
    pub fn seek(&mut self, time_seconds: f32) -> Result<(), AnimationError> {
        if !time_seconds.is_finite() {
            return Err(AnimationError::InvalidTime);
        }
        self.time_seconds = time_seconds.clamp(0.0, self.clip.duration_seconds());
        Ok(())
    }
    pub fn advance(&mut self, delta_seconds: f32) -> Result<f32, AnimationError> {
        if !delta_seconds.is_finite() || delta_seconds < 0.0 {
            return Err(AnimationError::InvalidTime);
        }
        if self.state == PlaybackState::Playing {
            let delta = delta_seconds * self.playback_rate;
            let next = self.time_seconds + delta;
            if !delta.is_finite() || !next.is_finite() {
                return Err(AnimationError::InvalidTime);
            }
            if self.looping {
                let duration = self.clip.duration_seconds();
                self.time_seconds = next.rem_euclid(duration);
            } else {
                self.time_seconds = next.clamp(0.0, self.clip.duration_seconds());
                let reached_forward_end =
                    self.playback_rate > 0.0 && self.time_seconds >= self.clip.duration_seconds();
                let reached_reverse_end = self.playback_rate < 0.0 && self.time_seconds <= 0.0;
                if reached_forward_end || reached_reverse_end {
                    self.state = PlaybackState::Paused;
                }
            }
        }
        Ok(self.time_seconds)
    }
    pub fn apply(&self, scene: &mut Scene) -> Result<(), AnimationError> {
        self.clip.apply(scene, self.time_seconds)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimationError {
    EmptyName,
    EmptyTrack,
    InvalidDuration,
    InvalidTime,
    InvalidPlaybackRate,
    UnorderedKeyframes,
    KeyframeAfterDuration,
    Scene(SceneError),
}

impl std::fmt::Display for AnimationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "animation error: {self:?}")
    }
}
impl std::error::Error for AnimationError {}

fn interpolate_transform(left: Transform, right: Transform, amount: f32) -> Transform {
    let lerp = |a: Vec3, b: Vec3| a + (b - a) * amount;
    Transform {
        translation: lerp(left.translation, right.translation),
        rotation: lerp(left.rotation, right.rotation),
        scale: lerp(left.scale, right.scale),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AnimationClip, AnimationPlayer, Interpolation, PlaybackState, TransformKeyframe,
        TransformTrack,
    };
    use crate::{SceneNode, Transform, Vec3};

    #[test]
    fn linear_track_samples_transform_components() {
        let node = SceneNode::new("animated").expect("node");
        let track = TransformTrack::new(
            node.id(),
            Interpolation::Linear,
            vec![
                TransformKeyframe::new(0.0, Transform::IDENTITY).expect("first"),
                TransformKeyframe::new(
                    2.0,
                    Transform::new(
                        Vec3::new(4.0, 2.0, 0.0),
                        Vec3::ZERO,
                        Vec3::new(3.0, 3.0, 3.0),
                    )
                    .expect("transform"),
                )
                .expect("second"),
            ],
        )
        .expect("track");
        let sample = track.sample(1.0);
        assert_eq!(sample.translation, Vec3::new(2.0, 1.0, 0.0));
        assert_eq!(sample.scale, Vec3::new(2.0, 2.0, 2.0));
    }

    #[test]
    fn clip_applies_sampled_transforms_and_rejects_non_finite_time() {
        let node = SceneNode::new("animated scene node").expect("node");
        let node_id = node.id();
        let mut scene = crate::Scene::new();
        scene.add_root(node).expect("add node");
        let track = TransformTrack::new(
            node_id,
            Interpolation::Linear,
            vec![
                TransformKeyframe::new(0.0, Transform::IDENTITY).expect("first"),
                TransformKeyframe::new(
                    1.0,
                    Transform::new(
                        Vec3::new(3.0, 0.0, 0.0),
                        Vec3::ZERO,
                        Vec3::new(2.0, 2.0, 2.0),
                    )
                    .expect("transform"),
                )
                .expect("second"),
            ],
        )
        .expect("track");
        let clip = AnimationClip::new("translate", 1.0, vec![track]).expect("clip");
        clip.apply(&mut scene, 0.5).expect("apply clip");
        let transform = scene.node(node_id).expect("animated node").transform();
        assert_eq!(transform.translation, Vec3::new(1.5, 0.0, 0.0));
        assert_eq!(transform.scale, Vec3::new(1.5, 1.5, 1.5));
        assert_eq!(
            clip.apply(&mut scene, f32::NAN),
            Err(super::AnimationError::InvalidTime)
        );
    }

    #[test]
    fn track_rejects_invalid_keyframes_even_when_constructed_directly() {
        let node = SceneNode::new("animated").expect("node");
        let keyframe = TransformKeyframe {
            time_seconds: f32::NAN,
            transform: Transform::IDENTITY,
        };
        assert_eq!(
            TransformTrack::new(node.id(), Interpolation::Linear, vec![keyframe]),
            Err(super::AnimationError::InvalidTime),
        );
    }

    #[test]
    fn animation_player_advances_and_loops_deterministically() {
        let node = SceneNode::new("animated").expect("node");
        let track = TransformTrack::new(
            node.id(),
            Interpolation::Linear,
            vec![
                TransformKeyframe::new(0.0, Transform::IDENTITY).expect("first"),
                TransformKeyframe::new(2.0, Transform::IDENTITY).expect("last"),
            ],
        )
        .expect("track");
        let clip = AnimationClip::new("idle", 2.0, vec![track]).expect("clip");
        let mut player = AnimationPlayer::new(clip);
        player.play();
        assert_eq!(player.advance(2.5).expect("advance"), 0.5);
        player.pause();
        assert_eq!(player.state(), PlaybackState::Paused);
    }
}
