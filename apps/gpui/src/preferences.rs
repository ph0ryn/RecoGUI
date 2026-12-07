//! JSON persistence for desktop UI preferences.
//!
//! Missing files, unreadable payloads and unknown keys all fall back to the defaults so a
//! previous release or a hand-edited file can never prevent the application from starting.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UiPreferences {
    pub default_input_device_id: Option<String>,
    pub transcription_language: Option<String>,
    pub last_session_id: Option<String>,
}

#[derive(Debug, Error)]
pub enum PreferenceError {
    #[error("failed to access UI preferences: {0}")]
    Io(#[from] io::Error),
    #[error("failed to serialize UI preferences: {0}")]
    Encode(#[from] serde_json::Error),
}

#[derive(Clone, Debug)]
pub struct PreferenceStore {
    path: PathBuf,
}

impl PreferenceStore {
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the stored preferences, falling back to the defaults when they are absent or
    /// unreadable.
    #[must_use]
    pub fn load(&self) -> UiPreferences {
        fs::read_to_string(&self.path)
            .ok()
            .and_then(|contents| serde_json::from_str(&contents).ok())
            .unwrap_or_default()
    }

    /// Writes the preferences atomically so an interrupted write cannot corrupt the file.
    pub fn save(&self, preferences: &UiPreferences) -> Result<(), PreferenceError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let contents = serde_json::to_vec_pretty(preferences)?;
        let staging = self.path.with_extension("json.tmp");
        fs::write(&staging, contents)?;
        fs::rename(&staging, &self.path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_round_trip_as_camel_case_json() {
        let temporary = tempfile::tempdir().unwrap();
        let store = PreferenceStore::new(temporary.path().join("nested/ui-preferences.json"));
        let preferences = UiPreferences {
            default_input_device_id: Some("microphone-1".into()),
            transcription_language: Some("ja".into()),
            last_session_id: Some("session-9".into()),
        };

        store.save(&preferences).unwrap();

        assert_eq!(store.load(), preferences);
        let raw = fs::read_to_string(store.path()).unwrap();
        assert!(raw.contains("\"defaultInputDeviceId\""));
        assert!(raw.contains("\"transcriptionLanguage\""));
        assert!(raw.contains("\"lastSessionId\""));
    }

    #[test]
    fn missing_file_loads_the_defaults() {
        let temporary = tempfile::tempdir().unwrap();
        let store = PreferenceStore::new(temporary.path().join("ui-preferences.json"));

        assert_eq!(store.load(), UiPreferences::default());
    }

    #[test]
    fn corrupt_file_loads_the_defaults() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("ui-preferences.json");
        fs::write(&path, b"{ not json").unwrap();
        let store = PreferenceStore::new(&path);

        assert_eq!(store.load(), UiPreferences::default());
    }

    #[test]
    fn partial_file_keeps_the_missing_fields_at_their_defaults() {
        let temporary = tempfile::tempdir().unwrap();
        let path = temporary.path().join("ui-preferences.json");
        fs::write(
            &path,
            br#"{"lastSessionId":"session-2","unknown":"ignored"}"#,
        )
        .unwrap();
        let store = PreferenceStore::new(&path);

        assert_eq!(
            store.load(),
            UiPreferences {
                default_input_device_id: None,
                transcription_language: None,
                last_session_id: Some("session-2".into()),
            }
        );
    }
}
