//! Bounding-sphere and view-frustum culling utilities.

use crate::{Mat4, Mesh, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoundingSphere {
    pub center: Vec3,
    pub radius: f32,
}

impl BoundingSphere {
    pub fn from_mesh(mesh: &Mesh) -> Self {
        mesh.local_bounds()
    }

    pub(crate) fn from_vertices(vertices: &[crate::MeshVertex]) -> Self {
        let mut minimum = Vec3::new(f32::INFINITY, f32::INFINITY, f32::INFINITY);
        let mut maximum = Vec3::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for vertex in vertices {
            let point = Vec3::new(vertex.position[0], vertex.position[1], vertex.position[2]);
            minimum.x = minimum.x.min(point.x);
            minimum.y = minimum.y.min(point.y);
            minimum.z = minimum.z.min(point.z);
            maximum.x = maximum.x.max(point.x);
            maximum.y = maximum.y.max(point.y);
            maximum.z = maximum.z.max(point.z);
        }
        let center = (minimum + maximum) * 0.5;
        let radius = vertices.iter().fold(0.0_f32, |radius, vertex| {
            let point = Vec3::new(vertex.position[0], vertex.position[1], vertex.position[2]);
            radius.max((point - center).length())
        });
        Self { center, radius }
    }

    pub fn transformed(self, transform: Mat4) -> Self {
        // sqrt(||A||_1 * ||A||_infinity) is a conservative upper bound
        // on the largest singular value, including parent-induced shear.
        let max_row_sum = [
            transform.0[0].abs() + transform.0[4].abs() + transform.0[8].abs(),
            transform.0[1].abs() + transform.0[5].abs() + transform.0[9].abs(),
            transform.0[2].abs() + transform.0[6].abs() + transform.0[10].abs(),
        ]
        .into_iter()
        .fold(0.0_f32, f32::max);
        let max_column_sum = [
            transform.0[0].abs() + transform.0[1].abs() + transform.0[2].abs(),
            transform.0[4].abs() + transform.0[5].abs() + transform.0[6].abs(),
            transform.0[8].abs() + transform.0[9].abs() + transform.0[10].abs(),
        ]
        .into_iter()
        .fold(0.0_f32, f32::max);
        let maximum_scale = (max_row_sum * max_column_sum).sqrt();
        Self {
            center: transform.transform_point(self.center),
            radius: self.radius * maximum_scale,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Plane {
    normal: Vec3,
    distance: f32,
}

impl Plane {
    fn from_coefficients(coefficients: [f32; 4]) -> Option<Self> {
        if coefficients.iter().any(|value| !value.is_finite()) {
            return None;
        }
        let normal = Vec3::new(coefficients[0], coefficients[1], coefficients[2]);
        let length = normal.length();
        (length.is_finite() && length > 1.0e-6).then(|| Self {
            normal: normal / length,
            distance: coefficients[3] / length,
        })
    }

    fn contains_sphere(self, sphere: BoundingSphere) -> bool {
        self.normal.dot(sphere.center) + self.distance >= -sphere.radius
    }
}

/// Six normalized clip planes for the WGPU depth range (0..=1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum {
    planes: [Plane; 6],
}

impl Frustum {
    pub fn from_view_projection(matrix: Mat4) -> Option<Self> {
        let row = |index: usize| -> [f32; 4] {
            [
                matrix.0[index],
                matrix.0[4 + index],
                matrix.0[8 + index],
                matrix.0[12 + index],
            ]
        };
        let r0 = row(0);
        let r1 = row(1);
        let r2 = row(2);
        let r3 = row(3);
        let combine = |left: [f32; 4], right: [f32; 4], sign: f32| {
            [
                left[0] + sign * right[0],
                left[1] + sign * right[1],
                left[2] + sign * right[2],
                left[3] + sign * right[3],
            ]
        };
        let coefficients = [
            combine(r3, r0, 1.0),
            combine(r3, r0, -1.0),
            combine(r3, r1, 1.0),
            combine(r3, r1, -1.0),
            r2,
            combine(r3, r2, -1.0),
        ];
        let planes = coefficients.map(Plane::from_coefficients);
        Some(Self {
            planes: [
                planes[0]?, planes[1]?, planes[2]?, planes[3]?, planes[4]?, planes[5]?,
            ],
        })
    }

    pub fn intersects_sphere(self, sphere: BoundingSphere) -> bool {
        // Invalid/overflowed bounds fail open: culling must not silently make
        // otherwise drawable scene geometry disappear.
        !sphere.center.is_finite()
            || !sphere.radius.is_finite()
            || sphere.radius < 0.0
            || self
                .planes
                .into_iter()
                .all(|plane| plane.contains_sphere(sphere))
    }
}

#[cfg(test)]
mod tests {
    use super::{BoundingSphere, Frustum};
    use crate::{Mat4, Mesh, Vec3};

    #[test]
    fn identity_clip_frustum_uses_zero_to_one_depth() {
        let frustum = Frustum::from_view_projection(Mat4::IDENTITY).expect("identity planes");
        assert!(frustum.intersects_sphere(BoundingSphere {
            center: Vec3::new(0.0, 0.0, 0.5),
            radius: 0.1
        }));
        assert!(!frustum.intersects_sphere(BoundingSphere {
            center: Vec3::new(3.0, 0.0, 0.5),
            radius: 0.1
        }));
        assert!(!frustum.intersects_sphere(BoundingSphere {
            center: Vec3::new(0.0, 0.0, -1.0),
            radius: 0.1
        }));
        assert!(frustum.intersects_sphere(BoundingSphere {
            center: Vec3::ZERO,
            radius: f32::INFINITY
        }));
    }

    #[test]
    fn mesh_bounds_are_transformed_with_non_uniform_scale() {
        let mesh = Mesh::cube([1.0; 4]).expect("cube");
        let bounds = BoundingSphere::from_mesh(&mesh);
        assert!((bounds.radius - 3.0_f32.sqrt() * 0.5).abs() < 1.0e-5);
        let transform = Mat4([
            2.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 5.0, 6.0, 7.0, 1.0,
        ]);
        let world = bounds.transformed(transform);
        assert_eq!(world.center, Vec3::new(5.0, 6.0, 7.0));
        assert!((world.radius - 3.0_f32.sqrt() * 2.0).abs() < 1.0e-5);
    }
}
