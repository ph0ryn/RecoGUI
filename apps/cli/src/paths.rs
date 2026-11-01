use std::path::{Path, PathBuf};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PathError {
    #[error("the operating system did not provide an application data directory")]
    AppDataUnavailable,
    #[error("the Silero VAD asset was not found")]
    VadAssetMissing,
    #[error("failed to access application path: {0}")]
    Io(#[from] std::io::Error),
}

pub struct AppPaths {
    pub database: PathBuf,
    pub vad_asset: PathBuf,
}

impl AppPaths {
    pub fn resolve_cli() -> Result<Self, PathError> {
        let home = std::env::var_os("HOME").ok_or(PathError::AppDataUnavailable)?;
        let root = PathBuf::from(home)
            .join("Library/Application Support")
            .join(reco_core::APPLICATION_ID);
        let executable = std::env::current_exe()?;
        let development =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src-tauri/vad/silero_vad.onnx");
        let vad_asset = find_vad_asset(&executable, &development)?;
        std::fs::create_dir_all(&root)?;
        Ok(Self {
            database: root.join("reco.sqlite3"),
            vad_asset,
        })
    }
}

fn find_vad_asset(executable: &Path, development: &Path) -> Result<PathBuf, PathError> {
    let directory = executable.parent().ok_or(PathError::VadAssetMissing)?;
    let asset = if directory.file_name().is_some_and(|name| name == "MacOS")
        && directory
            .parent()
            .is_some_and(|parent| parent.file_name().is_some_and(|name| name == "Contents"))
    {
        // A packaged CLI must use its bundle, never a developer checkout as a fallback.
        directory.join("../Resources/vad/silero_vad.onnx")
    } else {
        development.to_path_buf()
    };
    if !asset.is_file() {
        return Err(PathError::VadAssetMissing);
    }
    Ok(asset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packaged_cli_resolves_vad_relative_to_its_executable() {
        let temporary = tempfile::tempdir().unwrap();
        let contents = temporary.path().join("RecoGUI.app/Contents");
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();
        let asset = contents.join("Resources/vad/silero_vad.onnx");
        std::fs::create_dir_all(asset.parent().unwrap()).unwrap();
        std::fs::write(&asset, b"fixture").unwrap();
        let resolved = find_vad_asset(
            &contents.join("MacOS/reco-cli"),
            Path::new("missing-development"),
        )
        .unwrap();
        assert_eq!(
            resolved.canonicalize().unwrap(),
            asset.canonicalize().unwrap()
        );
    }

    #[test]
    fn packaged_cli_does_not_hide_missing_bundle_assets_with_development_assets() {
        let temporary = tempfile::tempdir().unwrap();
        let development = temporary.path().join("development.onnx");
        std::fs::write(&development, b"fixture").unwrap();
        let executable = temporary.path().join("RecoGUI.app/Contents/MacOS/reco-cli");
        assert!(matches!(
            find_vad_asset(&executable, &development),
            Err(PathError::VadAssetMissing)
        ));
        assert_eq!(
            find_vad_asset(
                &temporary.path().join("target/debug/reco-cli"),
                &development
            )
            .unwrap(),
            development
        );
    }
}
