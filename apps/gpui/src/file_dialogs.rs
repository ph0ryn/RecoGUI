//! Native file dialogs for audio import and transcript export.

use std::path::PathBuf;

use reco_core::{api_types::ExportFormat, application_core::media::SUPPORTED_AUDIO_EXTENSIONS};

/// Opens a multiple-selection dialog restricted to the supported audio formats.
///
/// A cancelled dialog yields no paths, which the caller reports as a cancellation rather than an
/// error.
pub async fn pick_audio_files() -> Vec<PathBuf> {
    rfd::AsyncFileDialog::new()
        .add_filter("Audio", SUPPORTED_AUDIO_EXTENSIONS)
        .pick_files()
        .await
        .map(|files| {
            files
                .into_iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        })
        .unwrap_or_default()
}

/// Opens a save dialog for an export destination.
pub async fn pick_export_destination(
    format: ExportFormat,
    session_count: usize,
) -> Option<PathBuf> {
    let extension = export_extension(format, session_count);
    rfd::AsyncFileDialog::new()
        .add_filter("Transcript", &[extension])
        .set_file_name(export_default_file_name(format, session_count))
        .save_file()
        .await
        .map(|file| file.path().to_path_buf())
}

/// A single transcript keeps its format extension; several transcripts are always published as a
/// ZIP archive.
#[must_use]
pub const fn export_extension(format: ExportFormat, session_count: usize) -> &'static str {
    if session_count == 1 {
        format.extension()
    } else {
        "zip"
    }
}

#[must_use]
pub fn export_default_file_name(format: ExportFormat, session_count: usize) -> String {
    format!("transcript.{}", export_extension(format, session_count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_import_offers_every_supported_extension() {
        assert_eq!(SUPPORTED_AUDIO_EXTENSIONS.len(), 9);
        for extension in [
            "aac", "aif", "aiff", "caf", "flac", "m4a", "mp3", "ogg", "wav",
        ] {
            assert!(SUPPORTED_AUDIO_EXTENSIONS.contains(&extension));
        }
    }

    #[test]
    fn a_single_transcript_exports_with_its_own_extension() {
        assert_eq!(export_extension(ExportFormat::TimestampedTxt, 1), "txt");
        assert_eq!(export_extension(ExportFormat::Markdown, 1), "md");
        assert_eq!(export_extension(ExportFormat::Json, 1), "json");
        assert_eq!(export_extension(ExportFormat::Srt, 1), "srt");
        assert_eq!(export_extension(ExportFormat::Vtt, 1), "vtt");
        assert_eq!(
            export_default_file_name(ExportFormat::Markdown, 1),
            "transcript.md"
        );
    }

    #[test]
    fn several_transcripts_export_as_a_zip_archive() {
        for format in [
            ExportFormat::Txt,
            ExportFormat::TimestampedTxt,
            ExportFormat::Markdown,
            ExportFormat::Json,
            ExportFormat::Srt,
            ExportFormat::Vtt,
        ] {
            assert_eq!(export_extension(format, 2), "zip");
            assert_eq!(export_default_file_name(format, 2), "transcript.zip");
        }
    }
}
