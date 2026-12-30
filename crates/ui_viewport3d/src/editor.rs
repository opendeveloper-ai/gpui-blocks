//! Renderer-independent scene editing workflow.
//!
//! `SceneEditor` owns editor selection, transform snapping and grouped undo / redo.
//! The host owns pointer/keyboard bindings and schedules rendering after mutations.

use crate::interaction::{InteractionError, SceneHierarchyEntry, ScenePick, SceneSelection};
use crate::scene::{
    Scene, SceneError, SceneNode, SceneNodeId, SceneNodeLocation, SceneNodePlacement, Transform,
    Vec3,
};
use std::collections::BTreeSet;
use std::fmt;

const MIN_SCALE_ABS: f32 = 0.001;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    Replace,
    Add,
    Toggle,
    Range,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformSnapSettings {
    pub enabled: bool,
    pub translation_step: f32,
    pub rotation_step_radians: f32,
    pub scale_step: f32,
}

impl TransformSnapSettings {
    pub fn validate(self) -> Result<Self, SceneEditorError> {
        if !self.translation_step.is_finite()
            || self.translation_step <= 0.0
            || !self.rotation_step_radians.is_finite()
            || self.rotation_step_radians <= 0.0
            || !self.scale_step.is_finite()
            || self.scale_step <= 0.0
        {
            return Err(SceneEditorError::InvalidSnapSettings);
        }
        Ok(self)
    }
}

impl Default for TransformSnapSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            translation_step: 0.5,
            rotation_step_radians: 15.0_f32.to_radians(),
            scale_step: 0.1,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SceneEditorError {
    Scene(SceneError),
    InvalidSnapSettings,
    InvalidTransformDelta,
    SelectionRequired,
    SingleSelectionRequired,
    NoRangeAnchor,
    StateInvariant,
    SelectionState(InteractionError),
}

impl fmt::Display for SceneEditorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scene(error) => write!(formatter, "scene editor operation failed: {error}"),
            Self::InvalidSnapSettings => {
                formatter.write_str("transform snap increments must be finite and positive")
            }
            Self::InvalidTransformDelta => formatter.write_str(
                "transform deltas must be finite and scale multipliers must be positive",
            ),
            Self::SelectionRequired => formatter.write_str("select at least one scene node first"),
            Self::SingleSelectionRequired => {
                formatter.write_str("this operation requires exactly one selected scene node")
            }
            Self::NoRangeAnchor => {
                formatter.write_str("range selection needs an existing selection anchor")
            }
            Self::StateInvariant => {
                formatter.write_str("scene editor history could not restore a consistent state")
            }
            Self::SelectionState(error) => write!(
                formatter,
                "scene editor selection synchronization failed: {error}"
            ),
        }
    }
}

impl std::error::Error for SceneEditorError {}

impl From<SceneError> for SceneEditorError {
    fn from(error: SceneError) -> Self {
        Self::Scene(error)
    }
}

impl From<InteractionError> for SceneEditorError {
    fn from(error: InteractionError) -> Self {
        Self::SelectionState(error)
    }
}

#[derive(Clone, Debug)]
pub struct SceneEditorSnapshot {
    pub selected: Vec<SceneNodeId>,
    pub primary: Option<SceneNodeId>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_count: usize,
    pub redo_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeTransformEdit {
    pub node_id: SceneNodeId,
    pub before: Transform,
    pub after: Transform,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeVisibilityEdit {
    pub node_id: SceneNodeId,
    pub before: bool,
    pub after: bool,
}

#[derive(Clone, Debug)]
enum EditorCommand {
    Transforms(Vec<NodeTransformEdit>),
    Visibility(Vec<NodeVisibilityEdit>),
    Rename {
        node_id: SceneNodeId,
        before: String,
        after: String,
    },
    Insert(SceneNodePlacement),
    Remove(SceneNodePlacement),
    Reparent {
        node_id: SceneNodeId,
        before: SceneNodeLocation,
        after: SceneNodeLocation,
    },
    Batch(Vec<EditorCommand>),
}

impl EditorCommand {
    fn apply(&self, scene: &mut Scene, forward: bool) -> Result<(), SceneError> {
        match self {
            Self::Transforms(edits) => {
                for edit in edits {
                    let transform = if forward { edit.after } else { edit.before };
                    transform.validate()?;
                    if scene.node(edit.node_id).is_none() {
                        return Err(SceneError::NodeNotFound);
                    }
                }
                for edit in edits {
                    scene.set_node_transform(
                        edit.node_id,
                        if forward { edit.after } else { edit.before },
                    )?;
                }
                Ok(())
            }
            Self::Visibility(edits) => {
                if edits.iter().any(|edit| scene.node(edit.node_id).is_none()) {
                    return Err(SceneError::NodeNotFound);
                }
                for edit in edits {
                    scene.set_node_visible(
                        edit.node_id,
                        if forward { edit.after } else { edit.before },
                    )?;
                }
                Ok(())
            }
            Self::Rename {
                node_id,
                before,
                after,
            } => scene.set_node_name(
                *node_id,
                if forward {
                    after.clone()
                } else {
                    before.clone()
                },
            ),
            Self::Insert(placement) => {
                if forward {
                    scene.insert_node_placement(placement.clone())
                } else {
                    scene
                        .remove_node(placement.node_id())
                        .map(|_| ())
                        .ok_or(SceneError::NodeNotFound)
                }
            }
            Self::Remove(placement) => {
                if forward {
                    scene
                        .remove_node(placement.node_id())
                        .map(|_| ())
                        .ok_or(SceneError::NodeNotFound)
                } else {
                    scene.insert_node_placement(placement.clone())
                }
            }
            Self::Reparent {
                node_id,
                before,
                after,
            } => {
                let target = if forward { after } else { before };
                scene
                    .reparent_node(*node_id, target.parent_id, target.sibling_index)
                    .map(|_| ())
            }
            Self::Batch(commands) => {
                let ordered: Vec<&EditorCommand> = if forward {
                    commands.iter().collect()
                } else {
                    commands.iter().rev().collect()
                };
                let mut applied: Vec<&EditorCommand> = Vec::with_capacity(ordered.len());
                for command in ordered {
                    if let Err(error) = command.apply(scene, forward) {
                        for previous in applied.into_iter().rev() {
                            if previous.apply(scene, !forward).is_err() {
                                return Err(SceneError::InvalidTransform);
                            }
                        }
                        return Err(error);
                    }
                    applied.push(command);
                }
                Ok(())
            }
        }
    }
}

/// Multi-selection scene editor with bounded atomic history.
#[derive(Clone)]
pub struct SceneEditor {
    selected: BTreeSet<SceneNodeId>,
    primary: Option<SceneNodeId>,
    range_anchor: Option<SceneNodeId>,
    shared_selection: SceneSelection,
    snap: TransformSnapSettings,
    undo: Vec<EditorCommand>,
    redo: Vec<EditorCommand>,
    capacity: usize,
}

impl SceneEditor {
    pub fn new(history_capacity: usize) -> Self {
        Self {
            selected: BTreeSet::new(),
            primary: None,
            range_anchor: None,
            shared_selection: SceneSelection::default(),
            snap: TransformSnapSettings::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            capacity: history_capacity.max(1),
        }
    }

    pub fn snapshot(&self) -> SceneEditorSnapshot {
        SceneEditorSnapshot {
            selected: self.selected.iter().copied().collect(),
            primary: self.primary,
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
            undo_count: self.undo.len(),
            redo_count: self.redo.len(),
        }
    }

    pub fn selected_nodes(&self) -> impl Iterator<Item = SceneNodeId> + '_ {
        self.selected.iter().copied()
    }

    pub fn primary_selection(&self) -> Option<SceneNodeId> {
        self.primary
    }
    pub fn shared_selection(&self) -> SceneSelection {
        self.shared_selection.clone()
    }
    pub fn snap_settings(&self) -> TransformSnapSettings {
        self.snap
    }

    pub fn set_snap_settings(
        &mut self,
        settings: TransformSnapSettings,
    ) -> Result<(), SceneEditorError> {
        self.snap = settings.validate()?;
        Ok(())
    }

    pub fn select(
        &mut self,
        scene: &Scene,
        node_id: Option<SceneNodeId>,
        mode: SelectionMode,
    ) -> Result<(), SceneEditorError> {
        if node_id.is_some_and(|id| scene.node(id).is_none()) {
            return Err(SceneError::NodeNotFound.into());
        }
        match mode {
            SelectionMode::Replace => {
                self.selected.clear();
                if let Some(id) = node_id {
                    self.selected.insert(id);
                }
                self.range_anchor = node_id;
                self.primary = node_id;
            }
            SelectionMode::Add => {
                let id = node_id.ok_or(SceneEditorError::SelectionRequired)?;
                self.selected.insert(id);
                self.primary = Some(id);
                self.range_anchor.get_or_insert(id);
            }
            SelectionMode::Toggle => {
                let id = node_id.ok_or(SceneEditorError::SelectionRequired)?;
                if !self.selected.remove(&id) {
                    self.selected.insert(id);
                }
                self.primary = self
                    .selected
                    .contains(&id)
                    .then_some(id)
                    .or_else(|| self.selected.iter().next_back().copied());
                if self.selected.is_empty() {
                    self.range_anchor = None;
                }
            }
            SelectionMode::Range => {
                let target = node_id.ok_or(SceneEditorError::SelectionRequired)?;
                let anchor = self.range_anchor.ok_or(SceneEditorError::NoRangeAnchor)?;
                let ordered = scene
                    .hierarchy_entries()
                    .into_iter()
                    .map(|entry| entry.id)
                    .collect::<Vec<_>>();
                let start = ordered
                    .iter()
                    .position(|id| *id == anchor)
                    .ok_or(SceneEditorError::NoRangeAnchor)?;
                let end = ordered
                    .iter()
                    .position(|id| *id == target)
                    .ok_or(SceneError::NodeNotFound)?;
                self.selected.clear();
                for id in &ordered[start.min(end)..=start.max(end)] {
                    self.selected.insert(*id);
                }
                self.primary = Some(target);
            }
        }
        self.sync_shared_selection(scene)?;
        Ok(())
    }

    pub fn select_pick(
        &mut self,
        scene: &Scene,
        pick: Option<ScenePick>,
        extend: bool,
    ) -> Result<(), SceneEditorError> {
        let node = pick.map(|hit| hit.node_id);
        self.select(
            scene,
            node,
            if extend {
                SelectionMode::Toggle
            } else {
                SelectionMode::Replace
            },
        )
    }

    pub fn clear_selection(&mut self, scene: &Scene) -> Result<(), SceneEditorError> {
        self.selected.clear();
        self.primary = None;
        self.range_anchor = None;
        self.sync_shared_selection(scene)
    }

    /// Remove stale IDs after external scene mutations and synchronize the
    /// legacy single-selection handle used by existing hierarchy widgets.
    pub fn refresh(&mut self, scene: &Scene) -> Result<(), SceneEditorError> {
        self.selected.retain(|id| scene.node(*id).is_some());
        if self.primary.is_some_and(|id| !self.selected.contains(&id)) {
            self.primary = self.selected.iter().next_back().copied();
        }
        if self.range_anchor.is_some_and(|id| scene.node(id).is_none()) {
            self.range_anchor = self.primary;
        }
        self.sync_shared_selection(scene)
    }

    pub fn hierarchy(&self, scene: &Scene) -> Vec<SceneHierarchyEntry> {
        scene.hierarchy_entries()
    }

    pub fn create_node(
        &mut self,
        scene: &mut Scene,
        name: impl Into<String>,
        parent_id: Option<SceneNodeId>,
    ) -> Result<SceneNodeId, SceneEditorError> {
        if let Some(parent) = parent_id
            && scene.node(parent).is_none()
        {
            return Err(SceneError::NodeNotFound.into());
        }
        let node = SceneNode::new(name)?;
        let node_id = node.id();
        let sibling_index = match parent_id {
            Some(parent) => scene
                .node(parent)
                .map(|node| node.children().len())
                .ok_or(SceneError::NodeNotFound)?,
            None => scene.roots().len(),
        };
        let placement = SceneNodePlacement::new(parent_id, sibling_index, node);
        scene.insert_node_placement(placement.clone())?;
        self.record_applied(EditorCommand::Insert(placement));
        self.select(scene, Some(node_id), SelectionMode::Replace)?;
        Ok(node_id)
    }

    pub fn duplicate_selected(
        &mut self,
        scene: &mut Scene,
    ) -> Result<Vec<SceneNodeId>, SceneEditorError> {
        self.refresh(scene)?;
        if self.selected.is_empty() {
            return Err(SceneEditorError::SelectionRequired);
        }
        let targets = self.selected_roots(scene);
        let mut commands = Vec::with_capacity(targets.len());
        let mut duplicated = Vec::with_capacity(targets.len());
        for id in targets {
            match scene.duplicate_node(id) {
                Ok(placement) => {
                    duplicated.push(placement.node_id());
                    commands.push(EditorCommand::Insert(placement));
                }
                Err(error) => {
                    for command in commands.iter().rev() {
                        if command.apply(scene, false).is_err() {
                            return Err(SceneEditorError::StateInvariant);
                        }
                    }
                    return Err(error.into());
                }
            }
        }
        self.record_applied(EditorCommand::Batch(commands));
        self.selected = duplicated.iter().copied().collect();
        self.primary = duplicated.last().copied();
        self.range_anchor = self.primary;
        self.sync_shared_selection(scene)?;
        Ok(duplicated)
    }

    pub fn delete_selected(&mut self, scene: &mut Scene) -> Result<usize, SceneEditorError> {
        self.refresh(scene)?;
        if self.selected.is_empty() {
            return Err(SceneEditorError::SelectionRequired);
        }
        let mut targets = self.selected_roots(scene);
        targets.sort_by_key(|id| {
            let location = scene.node_location(*id).unwrap_or(SceneNodeLocation {
                parent_id: None,
                sibling_index: 0,
            });
            (
                location.parent_id,
                std::cmp::Reverse(location.sibling_index),
            )
        });
        let mut commands = Vec::with_capacity(targets.len());
        for id in &targets {
            match scene.remove_node_with_location(*id) {
                Some(placement) => commands.push(EditorCommand::Remove(placement)),
                None => {
                    let rollback = EditorCommand::Batch(commands);
                    if rollback.apply(scene, false).is_err() {
                        return Err(SceneEditorError::StateInvariant);
                    }
                    return Err(SceneError::NodeNotFound.into());
                }
            }
        }
        self.record_applied(EditorCommand::Batch(commands));
        self.selected.clear();
        self.primary = None;
        self.range_anchor = None;
        self.sync_shared_selection(scene)?;
        Ok(targets.len())
    }

    pub fn rename_primary(
        &mut self,
        scene: &mut Scene,
        name: impl Into<String>,
    ) -> Result<(), SceneEditorError> {
        self.refresh(scene)?;
        let id = self.primary.ok_or(SceneEditorError::SelectionRequired)?;
        if self.selected.len() != 1 {
            return Err(SceneEditorError::SingleSelectionRequired);
        }
        let before = scene
            .node(id)
            .ok_or(SceneError::NodeNotFound)?
            .name()
            .to_owned();
        let after = name.into();
        if after.trim().is_empty() {
            return Err(SceneError::EmptyNodeName.into());
        }
        if before == after {
            return Ok(());
        }
        scene.set_node_name(id, after.clone())?;
        self.record_applied(EditorCommand::Rename {
            node_id: id,
            before,
            after,
        });
        Ok(())
    }

    pub fn set_selected_visibility(
        &mut self,
        scene: &mut Scene,
        visible: bool,
    ) -> Result<usize, SceneEditorError> {
        self.refresh(scene)?;
        if self.selected.is_empty() {
            return Err(SceneEditorError::SelectionRequired);
        }
        let edits = self
            .selected
            .iter()
            .map(|id| {
                let node = scene.node(*id).ok_or(SceneError::NodeNotFound)?;
                Ok(NodeVisibilityEdit {
                    node_id: *id,
                    before: node.is_visible(),
                    after: visible,
                })
            })
            .collect::<Result<Vec<_>, SceneError>>()?;
        let changed = edits
            .iter()
            .filter(|edit| edit.before != edit.after)
            .count();
        if changed == 0 {
            return Ok(0);
        }
        let command = EditorCommand::Visibility(edits);
        command.apply(scene, true)?;
        self.record_applied(command);
        Ok(changed)
    }

    /// Reparent the selected top-level subtrees beneath a new parent (or make
    /// them roots when `new_parent` is `None`). A cycle is rejected atomically.
    pub fn reparent_selected(
        &mut self,
        scene: &mut Scene,
        new_parent: Option<SceneNodeId>,
    ) -> Result<usize, SceneEditorError> {
        self.refresh(scene)?;
        if self.selected.is_empty() {
            return Err(SceneEditorError::SelectionRequired);
        }
        if new_parent.is_some_and(|id| scene.node(id).is_none()) {
            return Err(SceneError::NodeNotFound.into());
        }
        let targets = self.selected_roots(scene);
        let mut commands = Vec::with_capacity(targets.len());
        for id in targets {
            let target_index = match new_parent {
                Some(parent) => scene
                    .node(parent)
                    .ok_or(SceneError::NodeNotFound)?
                    .children()
                    .len(),
                None => scene.roots().len(),
            };
            match scene.reparent_node(id, new_parent, target_index) {
                Ok((before, after)) => commands.push(EditorCommand::Reparent {
                    node_id: id,
                    before,
                    after,
                }),
                Err(error) => {
                    for command in commands.iter().rev() {
                        if command.apply(scene, false).is_err() {
                            return Err(SceneEditorError::StateInvariant);
                        }
                    }
                    return Err(error.into());
                }
            }
        }
        let count = commands.len();
        if count > 0 {
            self.record_applied(EditorCommand::Batch(commands));
        }
        self.refresh(scene)?;
        Ok(count)
    }

    pub fn begin_transform_session(
        &self,
        scene: &Scene,
    ) -> Result<TransformEditSession, SceneEditorError> {
        if self.selected.is_empty() {
            return Err(SceneEditorError::SelectionRequired);
        }
        let before = self
            .selected
            .iter()
            .map(|id| {
                let transform = scene.node(*id).ok_or(SceneError::NodeNotFound)?.transform();
                Ok(NodeTransformEdit {
                    node_id: *id,
                    before: transform,
                    after: transform,
                })
            })
            .collect::<Result<Vec<_>, SceneError>>()?;
        Ok(TransformEditSession {
            before,
            snap: self.snap,
            last_delta: TransformDelta::default(),
        })
    }

    pub fn apply_transform_delta(
        &mut self,
        scene: &mut Scene,
        delta: TransformDelta,
    ) -> Result<usize, SceneEditorError> {
        let mut session = self.begin_transform_session(scene)?;
        session.update(scene, delta)?;
        session.commit(scene, self)
    }

    pub fn undo(&mut self, scene: &mut Scene) -> Result<bool, SceneEditorError> {
        let Some(command) = self.undo.pop() else {
            return Ok(false);
        };
        if let Err(error) = command.apply(scene, false) {
            self.undo.push(command);
            return Err(error.into());
        }
        self.redo.push(command);
        self.refresh(scene)?;
        Ok(true)
    }

    pub fn redo(&mut self, scene: &mut Scene) -> Result<bool, SceneEditorError> {
        let Some(command) = self.redo.pop() else {
            return Ok(false);
        };
        if let Err(error) = command.apply(scene, true) {
            self.redo.push(command);
            return Err(error.into());
        }
        self.undo.push(command);
        self.refresh(scene)?;
        Ok(true)
    }

    pub fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    fn selected_roots(&self, scene: &Scene) -> Vec<SceneNodeId> {
        let hierarchy = scene.hierarchy_entries();
        let selected = &self.selected;
        hierarchy
            .iter()
            .filter(|entry| selected.contains(&entry.id))
            .filter(|entry| {
                let mut parent = entry.parent_id;
                while let Some(parent_id) = parent {
                    if selected.contains(&parent_id) {
                        return false;
                    }
                    parent = scene
                        .node_location(parent_id)
                        .and_then(|location| location.parent_id);
                }
                true
            })
            .map(|entry| entry.id)
            .collect()
    }

    fn sync_shared_selection(&self, scene: &Scene) -> Result<(), SceneEditorError> {
        self.shared_selection.select(scene, self.primary)?;
        Ok(())
    }

    fn record_applied(&mut self, command: EditorCommand) {
        self.undo.push(command);
        if self.undo.len() > self.capacity {
            let excess = self.undo.len() - self.capacity;
            self.undo.drain(0..excess);
        }
        self.redo.clear();
    }
}

impl Default for SceneEditor {
    fn default() -> Self {
        Self::new(256)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformDelta {
    pub translation: Vec3,
    pub rotation_radians: Vec3,
    /// Per-axis multiplicative factors; `Vec3::ONE` leaves scale unchanged.
    pub scale_factor: Vec3,
}

impl Default for TransformDelta {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation_radians: Vec3::ZERO,
            scale_factor: Vec3::ONE,
        }
    }
}

impl TransformDelta {
    pub fn validate(self) -> Result<(), SceneEditorError> {
        if !self.translation.is_finite()
            || !self.rotation_radians.is_finite()
            || !self.scale_factor.is_finite()
            || self.scale_factor.x <= 0.0
            || self.scale_factor.y <= 0.0
            || self.scale_factor.z <= 0.0
        {
            return Err(SceneEditorError::InvalidTransformDelta);
        }
        Ok(())
    }
}

/// Continuous multi-object transform gesture. Intermediate changes are live;
/// `commit` produces one undo step and `cancel` restores every original value.
#[derive(Clone, Debug)]
pub struct TransformEditSession {
    before: Vec<NodeTransformEdit>,
    snap: TransformSnapSettings,
    last_delta: TransformDelta,
}

impl TransformEditSession {
    pub fn update(
        &mut self,
        scene: &mut Scene,
        delta: TransformDelta,
    ) -> Result<(), SceneEditorError> {
        delta.validate()?;
        let delta = snap_delta(delta, self.snap);
        let mut edits = Vec::with_capacity(self.before.len());
        for original in &self.before {
            let mut after = original.before;
            after.translation = after.translation + delta.translation;
            after.rotation = after.rotation + delta.rotation_radians;
            after.scale = Vec3::new(
                snap_scale(after.scale.x * delta.scale_factor.x, self.snap),
                snap_scale(after.scale.y * delta.scale_factor.y, self.snap),
                snap_scale(after.scale.z * delta.scale_factor.z, self.snap),
            );
            after.validate()?;
            if scene.node(original.node_id).is_none() {
                return Err(SceneError::NodeNotFound.into());
            }
            edits.push(NodeTransformEdit {
                node_id: original.node_id,
                before: original.before,
                after,
            });
        }
        for edit in &edits {
            scene.set_node_transform(edit.node_id, edit.after)?;
        }
        self.before = edits;
        self.last_delta = delta;
        Ok(())
    }

    pub fn commit(
        self,
        scene: &Scene,
        editor: &mut SceneEditor,
    ) -> Result<usize, SceneEditorError> {
        let mut edits = Vec::with_capacity(self.before.len());
        for edit in self.before {
            let after = scene
                .node(edit.node_id)
                .ok_or(SceneError::NodeNotFound)?
                .transform();
            if after != edit.before {
                edits.push(NodeTransformEdit {
                    node_id: edit.node_id,
                    before: edit.before,
                    after,
                });
            }
        }
        let count = edits.len();
        if count > 0 {
            editor.record_applied(EditorCommand::Transforms(edits));
        }
        Ok(count)
    }

    pub fn cancel(self, scene: &mut Scene) -> Result<(), SceneEditorError> {
        if self
            .before
            .iter()
            .any(|edit| scene.node(edit.node_id).is_none())
        {
            return Err(SceneError::NodeNotFound.into());
        }
        for edit in self.before {
            scene.set_node_transform(edit.node_id, edit.before)?;
        }
        Ok(())
    }

    pub const fn last_delta(&self) -> TransformDelta {
        self.last_delta
    }
}

fn snap_delta(delta: TransformDelta, settings: TransformSnapSettings) -> TransformDelta {
    if !settings.enabled {
        return delta;
    }
    TransformDelta {
        translation: Vec3::new(
            snap_value(delta.translation.x, settings.translation_step),
            snap_value(delta.translation.y, settings.translation_step),
            snap_value(delta.translation.z, settings.translation_step),
        ),
        rotation_radians: Vec3::new(
            snap_value(delta.rotation_radians.x, settings.rotation_step_radians),
            snap_value(delta.rotation_radians.y, settings.rotation_step_radians),
            snap_value(delta.rotation_radians.z, settings.rotation_step_radians),
        ),
        scale_factor: delta.scale_factor,
    }
}

fn snap_scale(value: f32, settings: TransformSnapSettings) -> f32 {
    if settings.enabled {
        let snapped = snap_value(value, settings.scale_step);
        snapped.signum() * snapped.abs().max(MIN_SCALE_ABS)
    } else {
        value
    }
}

fn snap_value(value: f32, step: f32) -> f32 {
    (value / step).round() * step
}

#[cfg(test)]
mod tests {
    use super::{
        SceneEditor, SceneEditorError, SelectionMode, TransformDelta, TransformSnapSettings,
    };
    use crate::{Scene, SceneNode, Vec3};

    fn sample_scene() -> (Scene, crate::SceneNodeId, crate::SceneNodeId) {
        let mut scene = Scene::new();
        let mut parent = SceneNode::new("Group").expect("parent");
        let parent_id = parent.id();
        let child = SceneNode::new("Child").expect("child");
        let child_id = child.id();
        parent.add_child(child);
        scene.add_root(parent).expect("root");
        (scene, parent_id, child_id)
    }

    #[test]
    fn multi_selection_supports_add_toggle_and_range() {
        let mut scene = Scene::new();
        let mut ids = Vec::new();
        for name in ["A", "B", "C"] {
            let node = SceneNode::new(name).expect("node");
            ids.push(node.id());
            scene.add_root(node).expect("root");
        }
        let mut editor = SceneEditor::default();
        editor
            .select(&scene, Some(ids[0]), SelectionMode::Replace)
            .expect("select");
        editor
            .select(&scene, Some(ids[1]), SelectionMode::Add)
            .expect("add");
        editor
            .select(&scene, Some(ids[0]), SelectionMode::Toggle)
            .expect("toggle");
        assert_eq!(editor.snapshot().selected, vec![ids[1]]);
        editor
            .select(&scene, Some(ids[0]), SelectionMode::Replace)
            .expect("anchor");
        editor
            .select(&scene, Some(ids[2]), SelectionMode::Range)
            .expect("range");
        assert_eq!(editor.snapshot().selected.len(), 3);
    }

    #[test]
    fn create_rename_duplicate_delete_and_undo_restore_hierarchy() {
        let (mut scene, parent_id, _) = sample_scene();
        let mut editor = SceneEditor::default();
        let created = editor
            .create_node(&mut scene, "New", Some(parent_id))
            .expect("create");
        editor
            .rename_primary(&mut scene, "Renamed")
            .expect("rename");
        assert_eq!(scene.node(created).expect("node").name(), "Renamed");
        let duplicates = editor.duplicate_selected(&mut scene).expect("duplicate");
        assert_eq!(duplicates.len(), 1);
        assert_eq!(
            scene.node(duplicates[0]).expect("copy").name(),
            "Renamed Copy"
        );
        assert_eq!(editor.delete_selected(&mut scene).expect("delete"), 1);
        assert!(scene.node(duplicates[0]).is_none());
        assert!(editor.undo(&mut scene).expect("undo delete"));
        assert!(scene.node(duplicates[0]).is_some());
        assert!(editor.undo(&mut scene).expect("undo duplicate"));
        assert!(scene.node(duplicates[0]).is_none());
        assert!(editor.undo(&mut scene).expect("undo rename"));
        assert_eq!(scene.node(created).expect("node").name(), "New");
    }

    #[test]
    fn multi_transform_is_one_history_entry_and_can_be_cancelled() {
        let mut scene = Scene::new();
        let mut ids = Vec::new();
        for name in ["A", "B"] {
            let node = SceneNode::new(name).expect("node");
            ids.push(node.id());
            scene.add_root(node).expect("root");
        }
        let mut editor = SceneEditor::default();
        editor
            .select(&scene, Some(ids[0]), SelectionMode::Replace)
            .expect("select");
        editor
            .select(&scene, Some(ids[1]), SelectionMode::Add)
            .expect("add");
        let mut session = editor.begin_transform_session(&scene).expect("session");
        session
            .update(
                &mut scene,
                TransformDelta {
                    translation: Vec3::new(1.2, 0.0, 0.0),
                    ..TransformDelta::default()
                },
            )
            .expect("update");
        assert_eq!(session.commit(&scene, &mut editor).expect("commit"), 2);
        assert_eq!(editor.snapshot().undo_count, 1);
        assert!(editor.undo(&mut scene).expect("undo"));
        assert_eq!(
            scene.node(ids[0]).expect("node").transform().translation,
            Vec3::ZERO
        );
        let session = editor.begin_transform_session(&scene).expect("session");
        let mut session = session;
        session
            .update(
                &mut scene,
                TransformDelta {
                    translation: Vec3::X,
                    ..TransformDelta::default()
                },
            )
            .expect("update");
        session.cancel(&mut scene).expect("cancel");
        assert_eq!(
            scene.node(ids[1]).expect("node").transform().translation,
            Vec3::ZERO
        );
    }

    #[test]
    fn snap_settings_round_translation_to_grid() {
        let mut scene = Scene::new();
        let node = SceneNode::new("A").expect("node");
        let id = node.id();
        scene.add_root(node).expect("root");
        let mut editor = SceneEditor::default();
        editor
            .select(&scene, Some(id), SelectionMode::Replace)
            .expect("select");
        editor
            .set_snap_settings(TransformSnapSettings {
                enabled: true,
                translation_step: 0.5,
                ..TransformSnapSettings::default()
            })
            .expect("settings");
        editor
            .apply_transform_delta(
                &mut scene,
                TransformDelta {
                    translation: Vec3::new(0.74, 0.0, 0.0),
                    ..TransformDelta::default()
                },
            )
            .expect("transform");
        assert_eq!(scene.node(id).expect("node").transform().translation.x, 0.5);
        assert_eq!(editor.undo(&mut scene), Ok(true));
    }

    #[test]
    fn reparent_rejects_cycles_without_mutating_the_scene() {
        let (mut scene, parent, child) = sample_scene();
        let mut editor = SceneEditor::default();
        editor
            .select(&scene, Some(parent), SelectionMode::Replace)
            .expect("select");
        let revision = scene.revision();
        assert!(matches!(
            editor.reparent_selected(&mut scene, Some(child)),
            Err(SceneEditorError::Scene(crate::SceneError::HierarchyCycle))
        ));
        assert_eq!(scene.revision(), revision);
        assert_eq!(scene.node_location(parent).expect("parent").parent_id, None);
    }

    #[test]
    fn deleting_selected_parent_only_deletes_one_subtree_and_undo_restores_ids() {
        let (mut scene, parent, child) = sample_scene();
        let mut editor = SceneEditor::default();
        editor
            .select(&scene, Some(parent), SelectionMode::Replace)
            .expect("parent");
        editor
            .select(&scene, Some(child), SelectionMode::Add)
            .expect("child");
        assert_eq!(editor.delete_selected(&mut scene).expect("delete"), 1);
        assert!(scene.node(child).is_none());
        assert!(editor.undo(&mut scene).expect("undo"));
        assert!(scene.node(parent).is_some());
        assert!(scene.node(child).is_some());
    }

    #[test]
    fn invalid_snap_settings_are_rejected() {
        let mut editor = SceneEditor::default();
        assert!(matches!(
            editor.set_snap_settings(TransformSnapSettings {
                translation_step: 0.0,
                ..TransformSnapSettings::default()
            }),
            Err(SceneEditorError::InvalidSnapSettings)
        ));
    }
}
