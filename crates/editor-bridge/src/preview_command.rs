//! Shows a command before it is stored: the picture is the committed project with the command
//! applied, and the session keeps nothing of it.

use crate::bridge_ops::{format_session_error, merge_media_paths, parse_command_json};
use crate::playback::EnginePlayback;
use crate::reason;
use crate::session::EngineSession;
use editor_core::commands::Command;
use napi::bindgen_prelude::*;
use napi_derive::napi;
use std::collections::HashMap;

impl EnginePlayback {
    /// Hands the session's project to the playback, with `preview` applied when there is one.
    pub(crate) fn show_session(
        &self,
        session: &EngineSession,
        preview: Option<&Command>,
        composition_id: Option<&str>,
        media: Option<HashMap<String, String>>,
    ) -> Result<()> {
        let (projected, mut files) = {
            let guard = session
                .api
                .lock()
                .map_err(|_| Error::from_reason("session lock poisoned"))?;
            let api = guard
                .as_ref()
                .ok_or_else(|| Error::from_reason("no session yet: open a project first"))?;
            let previewed = preview
                .map(|command| api.preview(command))
                .transpose()
                .map_err(|e| reason(format_session_error(&e)))?;
            let projected = previewed
                .as_ref()
                .unwrap_or_else(|| api.project())
                .project_for_viewport(composition_id)
                .map_err(|e| reason(e.0))?;
            let files: HashMap<String, String> = api
                .media_files()
                .iter()
                .map(|(id, file)| (id.clone(), file.to_string_lossy().into_owned()))
                .collect();
            (projected, files)
        };
        files.extend(media.unwrap_or_default());
        self.clear_preview_doc();
        let files = merge_media_paths(&projected, Some(files));
        self.push_document(projected, files)?;
        Ok(())
    }
}

#[napi]
impl EnginePlayback {
    /// Draws the session's project as `command_json` would leave it, and the paused frame again.
    /// Every call starts from the committed project; `clear_preview_patch` or a commit ends it.
    #[napi]
    pub fn preview_command(
        &self,
        session: &EngineSession,
        command_json: String,
        composition_id: Option<String>,
    ) -> Result<()> {
        let command = parse_command_json(&command_json).map_err(reason)?;
        self.show_session(session, Some(&command), composition_id.as_deref(), None)?;
        self.redraw()
    }
}

#[cfg(test)]
#[path = "preview_command_tests.rs"]
mod tests;
