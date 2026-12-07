//! History presentation: day grouping, duration and timestamp formatting, and Japanese labels.
//!
//! Formatting is a pure function of a timestamp so it can be tested without a clock or a host
//! locale. Callers pass the current time for relative grouping.

use reco_core::api_types::{InputKind, SessionStatus};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// Parses the RFC 3339 timestamps the core stores for sessions.
pub fn parse_timestamp(value: &str) -> Result<OffsetDateTime, time::error::Parse> {
    OffsetDateTime::parse(value, &Rfc3339)
}

/// The group heading a history row belongs to: today, yesterday, or `M月D日`.
#[must_use]
pub fn day_group(timestamp: OffsetDateTime, now: OffsetDateTime) -> String {
    let date = timestamp.date();
    if date == now.date() {
        return "今日".into();
    }
    if Some(date) == now.date().previous_day() {
        return "昨日".into();
    }
    let month = u8::from(date.month());
    let day = date.day();
    format!("{month}月{day}日")
}

/// Formats a playback duration as `M:SS`, or `H:MM:SS` once it reaches an hour.
#[must_use]
pub fn format_duration(milliseconds: f64) -> String {
    let total_seconds = (milliseconds.max(0.0) / 1_000.0).round() as u64;
    let hours = total_seconds / 3_600;
    let minutes = (total_seconds % 3_600) / 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Formats a transcript offset as `MM:SS`.
#[must_use]
pub fn format_timestamp(milliseconds: f64) -> String {
    let total_seconds = (milliseconds.max(0.0) / 1_000.0).floor() as u64;
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    format!("{minutes:02}:{seconds:02}")
}

/// Formats a history row date as `M月D日 HH:MM`.
#[must_use]
pub fn format_date(timestamp: OffsetDateTime) -> String {
    let month = u8::from(timestamp.month());
    let day = timestamp.day();
    let hour = timestamp.hour();
    let minute = timestamp.minute();
    format!("{month}月{day}日 {hour:02}:{minute:02}")
}

#[must_use]
pub fn status_label(status: SessionStatus) -> &'static str {
    match status {
        SessionStatus::Abandoned => "異常終了",
        SessionStatus::Completed => "完了",
        SessionStatus::Failed => "失敗",
        SessionStatus::Paused => "一時停止",
        SessionStatus::Pausing => "一時停止処理中",
        SessionStatus::Preparing => "準備中",
        SessionStatus::Running => "処理中",
        SessionStatus::Stopped => "中断",
        SessionStatus::Stopping => "停止処理中",
    }
}

#[must_use]
pub fn input_kind_label(input_kind: InputKind) -> &'static str {
    match input_kind {
        InputKind::File => "ファイル",
        InputKind::Microphone => "マイク",
        InputKind::SystemAudio => "デスクトップ音声",
    }
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    #[test]
    fn timestamps_parse_as_rfc_3339() {
        let timestamp = parse_timestamp("2025-12-07T21:18:05.123456+00:00").unwrap();

        assert_eq!(timestamp, datetime!(2025-12-07 21:18:05.123456 UTC));
        assert!(parse_timestamp("not a timestamp").is_err());
    }

    #[test]
    fn day_groups_split_today_yesterday_and_older_dates() {
        let now = datetime!(2025-12-07 10:00 UTC);

        assert_eq!(day_group(datetime!(2025-12-07 00:00 UTC), now), "今日");
        assert_eq!(day_group(datetime!(2025-12-06 23:59 UTC), now), "昨日");
        assert_eq!(day_group(datetime!(2025-12-05 12:00 UTC), now), "12月5日");
        assert_eq!(day_group(datetime!(2024-01-31 12:00 UTC), now), "1月31日");
    }

    #[test]
    fn day_groups_handle_month_and_year_boundaries() {
        let now = datetime!(2026-01-01 00:05 UTC);

        assert_eq!(day_group(datetime!(2025-12-31 23:55 UTC), now), "昨日");
        assert_eq!(day_group(datetime!(2025-12-20 23:55 UTC), now), "12月20日");
    }

    #[test]
    fn durations_switch_to_hours_only_when_needed() {
        assert_eq!(format_duration(0.0), "0:00");
        assert_eq!(format_duration(5_000.0), "0:05");
        assert_eq!(format_duration(65_000.0), "1:05");
        assert_eq!(format_duration(59_600.0), "1:00");
        assert_eq!(format_duration(3_661_000.0), "1:01:01");
        assert_eq!(format_duration(-5_000.0), "0:00");
    }

    #[test]
    fn timestamps_truncate_to_seconds() {
        assert_eq!(format_timestamp(0.0), "00:00");
        assert_eq!(format_timestamp(5_900.0), "00:05");
        assert_eq!(format_timestamp(90_000.0), "01:30");
        assert_eq!(format_timestamp(3_600_000.0), "60:00");
    }

    #[test]
    fn dates_format_in_japanese_order() {
        assert_eq!(
            format_date(datetime!(2025-12-07 09:05 UTC)),
            "12月7日 09:05"
        );
    }

    #[test]
    fn statuses_and_input_kinds_have_japanese_labels() {
        assert_eq!(status_label(SessionStatus::Running), "処理中");
        assert_eq!(status_label(SessionStatus::Abandoned), "異常終了");
        assert_eq!(input_kind_label(InputKind::File), "ファイル");
        assert_eq!(input_kind_label(InputKind::SystemAudio), "デスクトップ音声");
    }
}
