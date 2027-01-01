//! An optional grant for one existing desktop profile. Only the fields below may
//! cross the protocol boundary. Always patch the original JSON, so even settings
//! this version does not understand survive an edit.

use crate::{desktop, overlay, storage};
use anyhow::{anyhow, ensure};
use serde_json::{Map, Value, json};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

mod design;
#[cfg(test)]
mod tests;

const GET: &str = "rustcapx_get_settings";
const SET: &str = "rustcapx_set_settings";
const OVERLAY: &str = "rustcapx_get_overlay";
const EDIT: &str = "rustcapx_edit_overlay";
const MAX_BYTES: u64 = 1024 * 1024;
const INVALID: &str = "Invalid desktop preferences or visual setting. Check the tool schema.";
const CHANGED: &str = "The profile changed or is unavailable. Restart the server to reload it.";
type Object = Map<String, Value>;

pub(super) struct Preferences {
    path: PathBuf,
    writable: bool,
    snapshot: Vec<u8>,
}

impl Preferences {
    pub(super) fn new(path: PathBuf, writable: bool) -> anyhow::Result<Self> {
        ensure!(
            path.file_name()
                .is_some_and(|name| name == "preferences.json"),
            "Select an existing RustCapX preferences.json"
        );
        let path = canonical_file(&path).ok_or_else(|| anyhow!("Cannot open preferences.json"))?;
        let snapshot =
            read(&path).ok_or_else(|| anyhow!("Cannot read preferences.json (1 MiB limit)"))?;
        let _: Object = serde_json::from_slice(&snapshot).map_err(|_| anyhow!(INVALID))?;
        desktop::visual_preferences(&snapshot).map_err(|_| anyhow!(INVALID))?;
        Ok(Self {
            path,
            writable,
            snapshot,
        })
    }

    pub(super) fn list(&self) -> Vec<Value> {
        let mut tools = vec![
            descriptor(
                GET,
                "Read visual settings",
                "Desktop appearance and analysis target in FPS from this server's profile \
                 snapshot. Restart the server to pick up external changes.",
                json!({}),
            ),
            descriptor(
                OVERLAY,
                "Read the HUD design",
                "HUD position, appearance and ordered metrics from this server's profile \
                 snapshot. Includes hidden metrics. A missing color uses the standard tint.",
                json!({}),
            ),
        ];
        if self.writable {
            tools.push(descriptor(
                SET,
                "Save visual settings",
                "Update the desktop appearance or analysis target in the selected profile. \
                 Takes effect on the next desktop launch.",
                json!({
                    "appearance": {"type": "string", "enum": ["light", "dark"]},
                    "target_fps": {"type": "number", "minimum": 1, "maximum": 1000}
                }),
            ));
            tools.push(descriptor(
                EDIT,
                "Edit the HUD design",
                "Save selected HUD fields for the next desktop launch. Positions and lengths \
                 use logical pixels. Does not start or enable the HUD.",
                design::properties(),
            ));
        }
        tools
    }

    pub(super) fn call(&mut self, name: &str, args: &Object) -> Result<Value, String> {
        match name {
            GET | OVERLAY if !args.is_empty() => return Err("This tool takes no arguments.".into()),
            GET | OVERLAY => return view(&self.snapshot, name),
            SET | EDIT if !self.writable => return Err("This profile is read-only.".into()),
            SET | EDIT if args.is_empty() => return Err("Specify at least one change.".into()),
            SET | EDIT => (),
            _ => return Err("Unknown preferences tool.".into()),
        }
        let mut fields: Object = serde_json::from_slice(&self.snapshot).map_err(|_| INVALID)?;
        if name == SET {
            for (key, value) in args {
                let field = match key.as_str() {
                    "appearance" if value.is_string() => "appearance",
                    "target_fps" if value.is_number() => "target",
                    _ => return Err(INVALID.into()),
                };
                fields.insert(field.into(), value.clone());
            }
        } else {
            let current = view(&self.snapshot, OVERLAY)?;
            let layout = fields.entry("layout").or_insert_with(|| current.clone());
            design::edit(layout.as_object_mut().ok_or(INVALID)?, &current, args)?;
        }
        // Validate the exact bytes that will reach the next desktop launch.
        let bytes = serde_json::to_vec_pretty(&fields).map_err(|_| INVALID)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("The updated profile would exceed the size limit.".into());
        }
        let result = view(&bytes, name)?;
        // Compare the entire profile, including fields invisible to this client.
        let _guard = storage::lock_preferences(&self.path)
            .map_err(|_| "Cannot lock the profile for editing. Try again.")?;
        if read(&self.path).as_deref() != Some(self.snapshot.as_slice()) {
            return Err(CHANGED.into());
        }
        storage::replace_settings(&self.path, &bytes)
            .map_err(|_| "Could not save the selected profile.")?;
        self.snapshot = bytes;
        Ok(result)
    }
}

fn canonical_file(path: &Path) -> Option<PathBuf> {
    let metadata = fs::symlink_metadata(path).ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return None;
        }
    }
    if !metadata.is_file() {
        return None;
    }
    fs::canonicalize(path).ok()
}

fn read(path: &Path) -> Option<Vec<u8>> {
    if canonical_file(path)? != path {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_BYTES).then_some(bytes)
}

fn view(bytes: &[u8], name: &str) -> Result<Value, String> {
    let (appearance, target, layout) = desktop::visual_preferences(bytes).map_err(|_| INVALID)?;
    if matches!(name, GET | SET) {
        return Ok(json!({"appearance": appearance, "target_fps": target}));
    }
    // The portable encoder normalizes ranges, completes the metric list and drops monitor IDs.
    let portable = overlay::profile::encode(&layout).map_err(|_| INVALID)?;
    let mut doc: Value = serde_json::from_slice(&portable).map_err(|_| INVALID)?;
    design::visible(doc["layout"].take()).map_err(String::from)
}

fn descriptor(name: &str, title: &str, description: &str, properties: Value) -> Value {
    let read = matches!(name, GET | OVERLAY);
    json!({
        "name": name, "title": title, "description": description,
        "inputSchema": {
            "type": "object", "properties": properties, "additionalProperties": false,
            "required": [], "minProperties": if read { 0 } else { 1 }
        },
        "annotations": {
            "readOnlyHint": read, "destructiveHint": !read,
            "idempotentHint": true, "openWorldHint": false
        }
    })
}
