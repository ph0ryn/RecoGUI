use super::*;

pub(super) fn current_state(
    transaction: &Transaction<'_>,
    session_id: &str,
) -> Result<(SessionState, u64), CoreError> {
    let value = transaction
        .query_row(
            "SELECT state, row_version FROM app_sessions WHERE session_id = ?1",
            [session_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound {
            entity: "session",
            id: session_id.into(),
        })?;
    Ok((SessionState::parse(&value.0)?, from_sql_u64(value.1)?))
}

pub(super) fn current_session_identity(
    transaction: &Transaction<'_>,
    session_id: &str,
) -> Result<(SessionState, u64, SourceKind), CoreError> {
    let value = transaction
        .query_row(
            "SELECT state, row_version, source_kind FROM app_sessions WHERE session_id = ?1",
            [session_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound {
            entity: "session",
            id: session_id.into(),
        })?;
    Ok((
        SessionState::parse(&value.0)?,
        from_sql_u64(value.1)?,
        SourceKind::parse(&value.2)?,
    ))
}

pub(super) fn mutation_receipt(
    transaction: &Transaction<'_>,
    session_id: &str,
) -> Result<SessionMutationReceipt, CoreError> {
    let value = transaction.query_row(
        r#"
        SELECT state, row_version, total_segments, recognized_segments, characters,
          media_duration_ms, ended_at
        FROM app_sessions WHERE session_id = ?1
        "#,
        [session_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, u32>(2)?,
                row.get::<_, u32>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        },
    )?;
    Ok(SessionMutationReceipt {
        session_id: session_id.into(),
        state: SessionState::parse(&value.0)?,
        row_version: from_sql_u64(value.1)?,
        total_segments: value.2,
        recognized_segments: value.3,
        characters: from_sql_u64(value.4)?,
        media_duration_ms: from_sql_u64(value.5)?,
        ended_at: value.6,
    })
}

pub(super) fn segment_receipt(
    transaction: &Transaction<'_>,
    session_id: &str,
    segment: &NewSegment,
) -> Result<SegmentMutationReceipt, CoreError> {
    let mutation = mutation_receipt(transaction, session_id)?;
    Ok(SegmentMutationReceipt {
        session_id: session_id.into(),
        segment: SegmentRecord {
            index: segment.index,
            start_sample: segment.start_sample,
            end_sample: segment.end_sample,
            split_reason: segment.split_reason,
            text: segment.text.clone(),
            raw_text: segment.raw_text.clone(),
            language: segment.language.clone(),
            diagnostics: serde_json::to_value(segment)
                .map_err(|error| CoreError::InvalidArgument(error.to_string()))?,
        },
        row_version: mutation.row_version,
        total_segments: mutation.total_segments,
        recognized_segments: mutation.recognized_segments,
        characters: mutation.characters,
        media_duration_ms: mutation.media_duration_ms,
    })
}

pub(super) fn update_search(
    transaction: &Transaction<'_>,
    session_id: &str,
) -> Result<(), CoreError> {
    let title = transaction
        .query_row(
            "SELECT title FROM app_sessions WHERE session_id = ?1",
            [session_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    let Some(title) = title else {
        return Ok(());
    };
    let mut statement = transaction
        .prepare("SELECT text FROM app_segments WHERE session_id = ?1 ORDER BY segment_index")?;
    let rows = statement.query_map([session_id], |row| row.get::<_, String>(0))?;
    let text = rows.collect::<Result<Vec<_>, _>>()?.join("\n");
    transaction.execute(
        "DELETE FROM app_session_search WHERE session_id = ?1",
        [session_id],
    )?;
    transaction.execute(
        "INSERT INTO app_session_search (session_id, title, text) VALUES (?1, ?2, ?3)",
        params![session_id, title, text],
    )?;
    Ok(())
}

pub(super) const fn terminal_state_for_stop(source_kind: SourceKind) -> SessionState {
    match source_kind {
        SourceKind::File => SessionState::Stopped,
        SourceKind::Microphone | SourceKind::SystemAudio => SessionState::Completed,
    }
}

pub(super) fn utc_now() -> Result<String, CoreError> {
    OffsetDateTime::now_utc()
        .format(format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second].[subsecond digits:6]+00:00"
        ))
        .map_err(|error| CoreError::BlockingTask(format!("could not format UTC time: {error}")))
}

pub(super) fn to_sql_u64(value: u64) -> Result<i64, CoreError> {
    i64::try_from(value)
        .map_err(|_| CoreError::InvalidArgument("integer exceeds SQLite range".into()))
}

pub(super) fn from_sql_u64(value: i64) -> Result<u64, CoreError> {
    u64::try_from(value)
        .map_err(|_| CoreError::Database(rusqlite::Error::IntegralValueOutOfRange(0, value)))
}

pub(super) fn parse_string_array(value: &str, field: &str) -> Result<Vec<String>, CoreError> {
    serde_json::from_str(value)
        .map_err(|error| CoreError::InvalidDatabase(format!("{field} is invalid: {error}")))
}
