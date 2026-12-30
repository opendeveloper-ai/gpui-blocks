//! CPU draw-batch planning shared by the WGPU renderer and offline tests.

use crate::{AlphaMode, SceneRenderItem};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DrawBatchPlan {
    pub opaque_batches: Vec<Vec<usize>>,
    pub transparent_items: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct BatchKey {
    mesh: u64,
    texture: Option<u64>,
    base_color: [u32; 4],
    ambient: u32,
    diffuse: u32,
    metallic: u32,
    roughness: u32,
    reflectance: u32,
    occlusion: u32,
}

impl BatchKey {
    fn from_item(item: &SceneRenderItem) -> Self {
        let color = item.material.base_color().map(f32::to_bits);
        let pbr = item.material.pbr();
        Self {
            mesh: item.mesh.id().get(),
            texture: item.material.texture().map(|texture| texture.id().get()),
            base_color: color,
            ambient: item.material.ambient().to_bits(),
            diffuse: item.material.diffuse().to_bits(),
            metallic: pbr.metallic().to_bits(),
            roughness: pbr.roughness().to_bits(),
            reflectance: pbr.reflectance().to_bits(),
            occlusion: pbr.ambient_occlusion().to_bits(),
        }
    }
}

/// Group compatible opaque objects for GPU instancing. Transparent objects
/// remain in original item order and are sorted per object by the renderer.
pub fn plan_draw_batches(items: &[SceneRenderItem]) -> DrawBatchPlan {
    let mut plan = DrawBatchPlan::default();
    let mut lookup = HashMap::<BatchKey, usize>::new();
    for (index, item) in items.iter().enumerate() {
        if item.material.alpha_mode() == AlphaMode::Blend {
            plan.transparent_items.push(index);
            continue;
        }
        let key = BatchKey::from_item(item);
        if let Some(batch_index) = lookup.get(&key).copied() {
            plan.opaque_batches[batch_index].push(index);
        } else {
            let batch_index = plan.opaque_batches.len();
            lookup.insert(key, batch_index);
            plan.opaque_batches.push(vec![index]);
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::plan_draw_batches;
    use crate::{AlphaMode, Material, Mesh, PbrMaterial, Scene, SceneNode};
    use std::sync::Arc;

    #[test]
    fn compatible_opaque_meshes_batch_but_transparent_items_stay_individual() {
        let mesh = Arc::new(Mesh::cube([1.0; 4]).expect("cube"));
        let mut scene = Scene::new();
        for index in 0..4 {
            let mut node = SceneNode::new(format!("node-{index}")).expect("node");
            let material = if index == 3 {
                Material::new([1.0; 4], 0.2, 0.8, AlphaMode::Blend).expect("transparent material")
            } else if index == 2 {
                Material::default()
                    .with_pbr(PbrMaterial::new(0.0, 0.2, 0.5, 1.0).expect("PBR material"))
            } else {
                Material::default()
            };
            node.set_mesh(Some(Arc::clone(&mesh)), material);
            scene.add_root(node).expect("add");
        }
        let items = scene.render_items().expect("items");
        let plan = plan_draw_batches(&items);
        assert_eq!(plan.opaque_batches, vec![vec![0, 1], vec![2]]);
        assert_eq!(plan.transparent_items, vec![3]);
    }
}
