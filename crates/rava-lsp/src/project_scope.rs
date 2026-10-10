//! Decode project selection before changing initialize or workspace state.
use crate::protocol_error::{Problem, RequestError};
use rava_tooling::workspace::{
    MAX_PROJECT_PATH_BYTES, MAX_PROJECT_ROOTS, ToolingWorkspace, path_from_uri,
};
use serde_json::Value;
use std::path::PathBuf;

struct Settings {
    toolchain: Option<PathBuf>,
    configuration: Option<String>,
}
fn settings(value: Option<&Value>, method: &str) -> Result<Option<Settings>, RequestError> {
    let Some(value) = value else { return Ok(None) };
    let object = value.as_object().ok_or_else(|| invalid(method))?;
    if !object.contains_key("toolchain") && !object.contains_key("configuration") {
        return Ok(None);
    }
    let row = match object.get("configuration") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let row = value
                .as_str()
                .filter(|row| !row.is_empty() && row.len() <= 4096)
                .ok_or_else(|| invalid(method))?;
            Some(row.to_owned())
        }
    };
    let selected = match object.get("toolchain") {
        Some(Value::Null) if row.is_none() => None,
        Some(value) => {
            let text = value
                .as_str()
                .filter(|text| !text.is_empty() && text.len() <= MAX_PROJECT_PATH_BYTES)
                .ok_or_else(|| invalid(method))?;
            let path = PathBuf::from(text);
            if !path.is_absolute() {
                return Err(invalid(method));
            }
            Some(path)
        }
        None => return Err(invalid(method)),
    };
    Ok(Some(Settings {
        toolchain: selected,
        configuration: row,
    }))
}

fn invalid(method: &str) -> RequestError {
    RequestError::new(Problem::Parameters, method)
}
fn file_uri(value: &Value, method: &str) -> Result<PathBuf, RequestError> {
    let uri = value.as_str().ok_or_else(|| invalid(method))?;
    if uri.len() > MAX_PROJECT_PATH_BYTES * 3 + 16 {
        return Err(invalid(method));
    }
    path_from_uri(uri).map_err(|error| RequestError::workspace(-32602, error))
}
fn folders(value: &Value, method: &str, nullable: bool) -> Result<Vec<PathBuf>, RequestError> {
    if nullable && value.is_null() {
        return Ok(Vec::new());
    }
    let values = value.as_array().ok_or_else(|| invalid(method))?;
    if values.len() > MAX_PROJECT_ROOTS {
        return Err(invalid(method));
    }
    let mut paths = Vec::new();
    paths
        .try_reserve_exact(values.len())
        .map_err(|_| invalid(method))?;
    for value in values {
        if !value["name"].is_string() {
            return Err(invalid(method));
        }
        paths.push(file_uri(&value["uri"], method)?);
    }
    Ok(paths)
}
pub(super) fn initialize(
    workspace: &mut ToolingWorkspace,
    params: &Value,
) -> Result<(), RequestError> {
    let method = "initialize";
    let paths = if let Some(value) = params.get("workspaceFolders") {
        folders(value, method, true)?
    } else if let Some(value) = params.get("rootUri") {
        if value.is_null() {
            Vec::new()
        } else {
            vec![file_uri(value, method)?]
        }
    } else if let Some(value) = params.get("rootPath").filter(|value| !value.is_null()) {
        let path = value.as_str().ok_or_else(|| invalid(method))?;
        if path.len() > MAX_PROJECT_PATH_BYTES {
            return Err(invalid(method));
        }
        vec![PathBuf::from(path)]
    } else {
        Vec::new()
    };
    let selected = settings(
        params
            .get("initializationOptions")
            .and_then(|value| value.get("rava")),
        method,
    )?;
    workspace
        .configure_projects(
            &paths,
            selected
                .as_ref()
                .and_then(|value| value.toolchain.as_deref()),
            selected
                .as_ref()
                .and_then(|value| value.configuration.as_deref()),
        )
        .map_err(|error| RequestError::workspace(-32602, error))
}
pub(super) fn configuration(
    workspace: &mut ToolingWorkspace,
    params: &Value,
) -> Result<(), rava_tooling::failure::WorkspaceError> {
    let method = "workspace/didChangeConfiguration";
    if let Some(value) = settings(
        params.get("settings").and_then(|value| value.get("rava")),
        method,
    )
    .map_err(|error| error.evidence)?
    {
        workspace.set_toolchain(value.toolchain.as_deref(), value.configuration.as_deref())?;
    }
    Ok(())
}
pub(super) fn update(
    workspace: &mut ToolingWorkspace,
    params: &Value,
) -> Result<(), rava_tooling::failure::WorkspaceError> {
    let method = "workspace/didChangeWorkspaceFolders";
    let added =
        folders(&params["event"]["added"], method, false).map_err(|error| error.evidence)?;
    let removed =
        folders(&params["event"]["removed"], method, false).map_err(|error| error.evidence)?;
    workspace.change_project_roots(&added, &removed)
}
