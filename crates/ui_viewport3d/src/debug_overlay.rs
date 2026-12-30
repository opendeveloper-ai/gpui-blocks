//! Renderer-neutral viewport debug geometry for grids, axes and world bounds.
//!
//! The returned line list is intentionally independent of WGPU. Hosts may
//! feed it to the built-in debug-line pass or their own overlay renderer.

use crate::{Scene, SceneError, Vec3};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DebugLine {
    pub start: Vec3,
    pub end: Vec3,
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DebugOverlayOptions {
    pub show_grid: bool,
    pub show_axes: bool,
    pub show_bounds: bool,
    pub grid_half_extent: f32,
    pub grid_divisions: u32,
}

impl Default for DebugOverlayOptions {
    fn default() -> Self {
        Self {
            show_grid: true,
            show_axes: true,
            show_bounds: false,
            grid_half_extent: 10.0,
            grid_divisions: 20,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DebugOverlayError {
    InvalidGridExtent,
    InvalidGridDivisions,
    Scene(SceneError),
}

impl fmt::Display for DebugOverlayError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidGridExtent => {
                formatter.write_str("debug grid half-extent must be finite and positive")
            }
            Self::InvalidGridDivisions => {
                formatter.write_str("debug grid divisions must be between 1 and 512")
            }
            Self::Scene(error) => write!(formatter, "debug overlay scene data is invalid: {error}"),
        }
    }
}
impl std::error::Error for DebugOverlayError {}
impl From<SceneError> for DebugOverlayError {
    fn from(error: SceneError) -> Self {
        Self::Scene(error)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DebugOverlay {
    lines: Vec<DebugLine>,
}

impl DebugOverlay {
    pub fn lines(&self) -> &[DebugLine] {
        &self.lines
    }
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn build(scene: &Scene, options: DebugOverlayOptions) -> Result<Self, DebugOverlayError> {
        if !options.grid_half_extent.is_finite()
            || options.grid_half_extent <= 0.0
            || options.grid_half_extent > 1_000_000.0
        {
            return Err(DebugOverlayError::InvalidGridExtent);
        }
        if options.grid_divisions == 0 || options.grid_divisions > 512 {
            return Err(DebugOverlayError::InvalidGridDivisions);
        }
        let mut output = Self::default();
        if options.show_grid {
            output.add_grid(options.grid_half_extent, options.grid_divisions);
        }
        if options.show_axes {
            output.add_axes(options.grid_half_extent);
        }
        if options.show_bounds {
            output.add_bounds(scene)?;
        }
        Ok(output)
    }

    fn add_grid(&mut self, half_extent: f32, divisions: u32) {
        let step = (half_extent * 2.0) / divisions as f32;
        for index in 0..=divisions {
            let coordinate = -half_extent + step * index as f32;
            let major = coordinate.abs() <= step * 0.5;
            let shade = if major { 0.42 } else { 0.22 };
            let alpha = if major { 0.85 } else { 0.52 };
            let color = [shade, shade, shade, alpha];
            self.lines.push(DebugLine {
                start: Vec3::new(coordinate, 0.0, -half_extent),
                end: Vec3::new(coordinate, 0.0, half_extent),
                color,
            });
            self.lines.push(DebugLine {
                start: Vec3::new(-half_extent, 0.0, coordinate),
                end: Vec3::new(half_extent, 0.0, coordinate),
                color,
            });
        }
    }

    fn add_axes(&mut self, half_extent: f32) {
        self.lines.push(DebugLine {
            start: Vec3::new(-half_extent, 0.0, 0.0),
            end: Vec3::new(half_extent, 0.0, 0.0),
            color: [0.92, 0.24, 0.27, 1.0],
        });
        self.lines.push(DebugLine {
            start: Vec3::new(0.0, -half_extent, 0.0),
            end: Vec3::new(0.0, half_extent, 0.0),
            color: [0.25, 0.82, 0.43, 1.0],
        });
        self.lines.push(DebugLine {
            start: Vec3::new(0.0, 0.0, -half_extent),
            end: Vec3::new(0.0, 0.0, half_extent),
            color: [0.25, 0.56, 0.96, 1.0],
        });
    }

    fn add_bounds(&mut self, scene: &Scene) -> Result<(), DebugOverlayError> {
        const EDGES: [[usize; 2]; 12] = [
            [0, 1],
            [1, 2],
            [2, 3],
            [3, 0],
            [4, 5],
            [5, 6],
            [6, 7],
            [7, 4],
            [0, 4],
            [1, 5],
            [2, 6],
            [3, 7],
        ];
        for item in scene.render_items()? {
            let mut minimum = [f32::INFINITY; 3];
            let mut maximum = [f32::NEG_INFINITY; 3];
            for vertex in item.mesh.vertices() {
                for axis in 0..3 {
                    minimum[axis] = minimum[axis].min(vertex.position[axis]);
                    maximum[axis] = maximum[axis].max(vertex.position[axis]);
                }
            }
            let corners = [
                Vec3::new(minimum[0], minimum[1], minimum[2]),
                Vec3::new(maximum[0], minimum[1], minimum[2]),
                Vec3::new(maximum[0], maximum[1], minimum[2]),
                Vec3::new(minimum[0], maximum[1], minimum[2]),
                Vec3::new(minimum[0], minimum[1], maximum[2]),
                Vec3::new(maximum[0], minimum[1], maximum[2]),
                Vec3::new(maximum[0], maximum[1], maximum[2]),
                Vec3::new(minimum[0], maximum[1], maximum[2]),
            ]
            .map(|corner| item.world_transform.transform_point(corner));
            for [start, end] in EDGES {
                self.lines.push(DebugLine {
                    start: corners[start],
                    end: corners[end],
                    color: [1.0, 0.72, 0.24, 0.95],
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{DebugOverlay, DebugOverlayError, DebugOverlayOptions};
    use crate::{Mesh, Scene, SceneNode};
    use std::sync::Arc;

    #[test]
    fn grid_and_axes_create_stable_debug_geometry() {
        let overlay =
            DebugOverlay::build(&Scene::new(), DebugOverlayOptions::default()).expect("overlay");
        assert_eq!(overlay.len(), 2 * 21 + 3);
    }

    #[test]
    fn bounds_are_generated_from_scene_meshes() {
        let mesh = Arc::new(Mesh::cube([1.0; 4]).expect("cube"));
        let mut node = SceneNode::new("cube").expect("node");
        node.set_mesh(Some(mesh), crate::Material::default());
        let mut scene = Scene::new();
        scene.add_root(node).expect("root");
        let overlay = DebugOverlay::build(
            &scene,
            DebugOverlayOptions {
                show_grid: false,
                show_axes: false,
                show_bounds: true,
                ..DebugOverlayOptions::default()
            },
        )
        .expect("bounds");
        assert_eq!(overlay.len(), 12);
    }

    #[test]
    fn bounds_follow_hierarchical_world_transforms() {
        let mesh = Arc::new(Mesh::cube([1.0; 4]).expect("cube"));
        let mut node = SceneNode::new("translated cube").expect("node");
        node.set_mesh(Some(mesh), crate::Material::default());
        node.set_transform(
            crate::Transform::new(
                crate::Vec3::new(2.0, 0.0, 0.0),
                crate::Vec3::ZERO,
                crate::Vec3::ONE,
            )
            .expect("transform"),
        )
        .expect("set transform");
        let mut scene = Scene::new();
        scene.add_root(node).expect("root");
        let overlay = DebugOverlay::build(
            &scene,
            DebugOverlayOptions {
                show_grid: false,
                show_axes: false,
                show_bounds: true,
                ..DebugOverlayOptions::default()
            },
        )
        .expect("bounds");
        let x_values = overlay
            .lines()
            .iter()
            .flat_map(|line| [line.start.x, line.end.x])
            .collect::<Vec<_>>();
        let minimum = x_values.iter().copied().fold(f32::INFINITY, f32::min);
        let maximum = x_values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!((minimum - 1.5).abs() < 1.0e-5);
        assert!((maximum - 2.5).abs() < 1.0e-5);
    }

    #[test]
    fn grid_settings_are_validated() {
        let error = DebugOverlay::build(
            &Scene::new(),
            DebugOverlayOptions {
                grid_divisions: 0,
                ..DebugOverlayOptions::default()
            },
        )
        .err();
        assert_eq!(error, Some(DebugOverlayError::InvalidGridDivisions));
        let huge = DebugOverlay::build(
            &Scene::new(),
            DebugOverlayOptions {
                grid_half_extent: f32::MAX,
                ..DebugOverlayOptions::default()
            },
        )
        .err();
        assert_eq!(huge, Some(DebugOverlayError::InvalidGridExtent));
    }
}
