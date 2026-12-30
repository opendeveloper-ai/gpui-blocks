use ui_viewport3d::{Scene, SceneEditor, SelectionMode, TransformDelta, Vec3};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut scene = Scene::new();
    let mut editor = SceneEditor::default();
    let first = editor.create_node(&mut scene, "First", None)?;
    let second = editor.create_node(&mut scene, "Second", None)?;
    editor.select(&scene, Some(first), SelectionMode::Replace)?;
    editor.select(&scene, Some(second), SelectionMode::Add)?;
    editor.apply_transform_delta(
        &mut scene,
        TransformDelta {
            translation: Vec3::new(1.0, 0.0, 0.0),
            ..TransformDelta::default()
        },
    )?;
    editor.undo(&mut scene)?;
    println!(
        "{} editable nodes; {} selected",
        scene.roots().len(),
        editor.snapshot().selected.len()
    );
    Ok(())
}
