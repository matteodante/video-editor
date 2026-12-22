//! The scene each nested composition instance is evaluated in.
//!
//! [`Scene::inside`] decides a precomp's frame (Time Remapping) and canvas (Continuous Rasterization), so one
//! composition can be drawn at a different size by each layer that nests it. The executor keeps the scene of every
//! nested instance it is inside, innermost last, and evaluates that instance's nodes in it, on the canvas its graph
//! output was compiled for.

use editor_core::compose::Scene;
use editor_core::project::{Content, Project, Timeline};
use std::collections::HashSet;

pub(super) fn check_composition_cycles(project: &Project) -> Result<(), String> {
    fn walk<'a>(
        project: &'a Project,
        timeline: &'a Timeline,
        active: &mut HashSet<&'a str>,
        done: &mut HashSet<&'a str>,
    ) -> Result<(), String> {
        for layer in timeline.layers() {
            let Content::Composition { id, .. } = &layer.content else {
                continue;
            };
            if active.contains(id.as_str()) {
                return Err(format!(
                    "render graph error: composition `{id}` recursively references itself"
                ));
            }
            if !done.contains(id.as_str())
                && let Some(comp) = project.compositions.get(id)
            {
                active.insert(id.as_str());
                walk(project, &comp.timeline, active, done)?;
                active.remove(id.as_str());
                done.insert(id.as_str());
            }
        }
        Ok(())
    }
    let mut active = HashSet::new();
    let mut done = HashSet::new();
    walk(project, &project.timeline, &mut active, &mut done)
}

#[derive(Default)]
pub(super) struct NestedScenes<'a> {
    open: Vec<(String, Scene<'a>)>,
}

impl<'a> NestedScenes<'a> {
    /// The scene the nodes of `comp_id` (`None` for the root) are evaluated in.
    pub(super) fn scene(
        &self,
        project: &'a Project,
        comp_id: Option<&str>,
        root_size: (u32, u32),
    ) -> Result<Scene<'a>, String> {
        let Some(id) = comp_id else {
            return Ok(Scene::root_at(project, root_size));
        };
        self.open
            .iter()
            .rev()
            .find(|(open, _)| open == id)
            .map(|(_, scene)| *scene)
            .ok_or_else(|| {
                format!("the composition `{id}` is evaluated outside the layer nesting it")
            })
    }

    /// Evaluates the nodes of `comp_id` in `scene`, with its canvas set to `canvas`, until [`NestedScenes::leave`].
    pub(super) fn enter(&mut self, comp_id: &str, scene: Scene<'a>, canvas: (u32, u32)) {
        let scene = Scene {
            canvas: (f64::from(canvas.0), f64::from(canvas.1)),
            ..scene
        };
        self.open.push((comp_id.to_owned(), scene));
    }

    pub(super) fn leave(&mut self) {
        self.open.pop();
    }
}
