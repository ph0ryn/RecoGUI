use std::path::{Path, PathBuf};

use tauri::{AppHandle, Manager};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PathError {
    #[error("the operating system did not provide an application data directory")]
    AppDataUnavailable,
    #[error("the bundled Silero VAD asset was not found")]
    VadAssetMissing,
    #[error("failed to access application path: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug)]
pub struct AppPaths {
    pub database: PathBuf,
    pub vad_asset: PathBuf,
}

impl AppPaths {
    pub fn resolve(app: &AppHandle) -> Result<Self, PathError> {
        let root = app
            .path()
            .app_data_dir()
            .map_err(|_| PathError::AppDataUnavailable)?;
        std::fs::create_dir_all(&root)?;
        let vad_asset = resolve_vad_asset(app)?;
        Ok(Self {
            database: root.join("reco.sqlite3"),
            vad_asset,
        })
    }

    pub fn resolve_cli() -> Result<Self, PathError> {
        let context = crate::app_context();
        let home = std::env::var_os("HOME").ok_or(PathError::AppDataUnavailable)?;
        let root = PathBuf::from(home)
            .join("Library/Application Support")
            .join(&context.config().identifier);
        std::fs::create_dir_all(&root)?;
        let resource =
            tauri::utils::platform::resource_dir(context.package_info(), &tauri::Env::default())
                .map_err(|_| PathError::VadAssetMissing)?;
        Ok(Self {
            database: root.join("reco.sqlite3"),
            vad_asset: find_vad_asset(resource)?,
        })
    }
}

fn resolve_vad_asset(app: &AppHandle) -> Result<PathBuf, PathError> {
    let resource = app
        .path()
        .resource_dir()
        .map_err(|_| PathError::VadAssetMissing)?;
    find_vad_asset(resource)
}

fn find_vad_asset(resource: PathBuf) -> Result<PathBuf, PathError> {
    let resource = resource.join("vad/silero_vad.onnx");
    let development = Path::new(env!("CARGO_MANIFEST_DIR")).join("vad/silero_vad.onnx");
    [resource, development]
        .into_iter()
        .find(|path| path.is_file())
        .ok_or(PathError::VadAssetMissing)
}
