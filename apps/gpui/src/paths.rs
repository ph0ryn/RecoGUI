//! Filesystem locations used by the desktop adapter.
//!
//! The database and UI preference files share the operating-system application-data
//! directory, which is the same namespace the CLI resolves. The Silero VAD asset is
//! resolved from the packaged bundle resources, or from the checkout during development.

use std::path::{Path, PathBuf};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PathError {
    #[error("the operating system did not provide a home directory")]
    HomeUnavailable,
    #[error("the Silero VAD asset was not found")]
    VadAssetMissing,
    #[error("failed to access application path: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub database: PathBuf,
    pub ui_preferences: PathBuf,
    pub vad_asset: PathBuf,
}

impl AppPaths {
    /// Resolves paths for the running process.
    pub fn resolve() -> Result<Self, PathError> {
        let home = std::env::var_os("HOME").ok_or(PathError::HomeUnavailable)?;
        let executable = std::env::current_exe()?;
        let development_asset =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/vad/silero_vad.onnx");
        Self::resolve_with(&executable, Path::new(&home), &development_asset)
    }

    /// Resolves paths from an explicit executable, home directory and development asset.
    pub fn resolve_with(
        executable: &Path,
        home: &Path,
        development_asset: &Path,
    ) -> Result<Self, PathError> {
        let root = application_data_dir(home);
        let vad_asset = find_vad_asset(executable, development_asset)?;
        std::fs::create_dir_all(&root)?;
        Ok(Self {
            database: root.join("reco.sqlite3"),
            ui_preferences: root.join("ui-preferences.json"),
            vad_asset,
        })
    }
}

fn application_data_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support")
        .join(reco_core::APPLICATION_ID)
}

fn find_vad_asset(executable: &Path, development_asset: &Path) -> Result<PathBuf, PathError> {
    let directory = executable.parent().ok_or(PathError::VadAssetMissing)?;
    let asset = if runs_from_app_bundle(directory) {
        // A packaged application must use its bundle, never a developer checkout.
        directory
            .parent()
            .ok_or(PathError::VadAssetMissing)?
            .join("Resources/vad/silero_vad.onnx")
    } else {
        development_asset.to_path_buf()
    };
    if !asset.is_file() {
        return Err(PathError::VadAssetMissing);
    }
    Ok(asset)
}

fn runs_from_app_bundle(executable_directory: &Path) -> bool {
    executable_directory
        .file_name()
        .is_some_and(|name| name == "MacOS")
        && executable_directory
            .parent()
            .is_some_and(|parent| parent.file_name().is_some_and(|name| name == "Contents"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_data_paths_share_the_namespace_with_the_cli() {
        let home = tempfile::tempdir().unwrap();
        let executable = home.path().join("target/debug/reco-gui");
        let development = home.path().join("assets/vad/silero_vad.onnx");
        std::fs::create_dir_all(development.parent().unwrap()).unwrap();
        std::fs::write(&development, b"fixture").unwrap();

        let paths = AppPaths::resolve_with(&executable, home.path(), &development).unwrap();
        let root = home
            .path()
            .join("Library/Application Support/com.ph0ryn.recogui");

        assert_eq!(paths.database, root.join("reco.sqlite3"));
        assert_eq!(paths.ui_preferences, root.join("ui-preferences.json"));
        assert_eq!(paths.vad_asset, development);
        assert!(root.is_dir());
    }

    #[test]
    fn bundled_application_resolves_vad_from_its_resources() {
        let temporary = tempfile::tempdir().unwrap();
        let contents = temporary.path().join("RecoGUI.app/Contents");
        let executable = contents.join("MacOS/reco-gui");
        std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
        let asset = contents.join("Resources/vad/silero_vad.onnx");
        std::fs::create_dir_all(asset.parent().unwrap()).unwrap();
        std::fs::write(&asset, b"fixture").unwrap();
        let development = temporary.path().join("missing-development.onnx");

        let paths = AppPaths::resolve_with(&executable, temporary.path(), &development).unwrap();

        assert_eq!(paths.vad_asset, asset);
    }

    #[test]
    fn bundled_application_does_not_fall_back_to_development_assets() {
        let temporary = tempfile::tempdir().unwrap();
        let development = temporary.path().join("assets/vad/silero_vad.onnx");
        std::fs::create_dir_all(development.parent().unwrap()).unwrap();
        std::fs::write(&development, b"fixture").unwrap();
        let executable = temporary.path().join("RecoGUI.app/Contents/MacOS/reco-gui");

        assert!(matches!(
            AppPaths::resolve_with(&executable, temporary.path(), &development),
            Err(PathError::VadAssetMissing)
        ));
    }

    #[test]
    fn development_binary_requires_the_checkout_asset() {
        let temporary = tempfile::tempdir().unwrap();
        let executable = temporary.path().join("target/debug/reco-gui");
        let missing = temporary.path().join("assets/vad/silero_vad.onnx");

        assert!(matches!(
            AppPaths::resolve_with(&executable, temporary.path(), &missing),
            Err(PathError::VadAssetMissing)
        ));
    }
}
