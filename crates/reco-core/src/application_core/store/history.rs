use super::*;

pub(super) fn rename_session(
    connection: &mut Connection,
    session_id: &str,
    expected_row_version: u64,
    title: &str,
) -> Result<SessionMutationReceipt, CoreError> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(CoreError::InvalidArgument(
            "session title must contain 1..=200 characters".into(),
        ));
    }
    let now = utc_now()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (_, current_version) = current_state(&transaction, session_id)?;
    if current_version != expected_row_version {
        return Err(CoreError::StaleVersion {
            entity: "session",
            expected: expected_row_version,
            actual: current_version,
        });
    }
    transaction.execute(
        "UPDATE app_sessions SET title = ?1, updated_at = ?2, row_version = row_version + 1 WHERE session_id = ?3 AND row_version = ?4",
        params![title, now, session_id, to_sql_u64(expected_row_version)?],
    )?;
    update_search(&transaction, session_id)?;
    let receipt = mutation_receipt(&transaction, session_id)?;
    transaction.commit()?;
    Ok(receipt)
}

pub(super) fn delete_sessions(
    connection: &mut Connection,
    sessions: &[DeleteSession],
) -> Result<usize, CoreError> {
    let identifiers: std::collections::HashSet<_> =
        sessions.iter().map(|session| &session.session_id).collect();
    if identifiers.len() != sessions.len()
        || sessions.is_empty()
        || sessions
            .iter()
            .any(|session| session.session_id.trim().is_empty())
    {
        return Err(CoreError::InvalidArgument(
            "history deletion requires unique session IDs".into(),
        ));
    }
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for session in sessions {
        let (state, actual_version) = current_state(&transaction, &session.session_id)?;
        if actual_version != session.expected_row_version {
            return Err(CoreError::StaleVersion {
                entity: "session",
                expected: session.expected_row_version,
                actual: actual_version,
            });
        }
        if !state.is_terminal() && state != SessionState::Paused {
            return Err(CoreError::InvalidState {
                entity: "session",
                expected: "paused or terminal".into(),
                actual: state.as_str().into(),
            });
        }
    }
    for session in sessions {
        transaction.execute(
            "DELETE FROM app_session_search WHERE session_id = ?1",
            [&session.session_id],
        )?;
        let deleted = transaction.execute(
            "DELETE FROM app_sessions WHERE session_id = ?1 AND row_version = ?2",
            params![
                session.session_id,
                to_sql_u64(session.expected_row_version)?
            ],
        )?;
        if deleted != 1 {
            return Err(CoreError::StaleVersion {
                entity: "session",
                expected: session.expected_row_version,
                actual: current_state(&transaction, &session.session_id)?.1,
            });
        }
    }
    transaction.commit()?;
    Ok(sessions.len())
}

pub(super) fn read_session_snapshot(
    path: &Path,
    session_id: &str,
    segment_offset: u32,
    segment_limit: u32,
) -> Result<SessionSnapshot, CoreError> {
    let mut connection = open_reader(path)?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Deferred)?;
    let raw = transaction
        .query_row(
            r#"
            SELECT state, title, source_kind, source_display_name, model, model_revision,
              language, detected_languages_json, sample_rate, started_at, ended_at, updated_at,
              media_duration_ms, total_segments, recognized_segments, characters, error_code,
              error_message, resume_sample, row_version
            FROM app_sessions WHERE session_id = ?1
            "#,
            [session_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, u32>(8)?,
                    row.get::<_, String>(9)?,
                    row.get::<_, Option<String>>(10)?,
                    row.get::<_, String>(11)?,
                    row.get::<_, i64>(12)?,
                    row.get::<_, u32>(13)?,
                    row.get::<_, u32>(14)?,
                    row.get::<_, i64>(15)?,
                    row.get::<_, Option<String>>(16)?,
                    row.get::<_, Option<String>>(17)?,
                    row.get::<_, i64>(18)?,
                    row.get::<_, i64>(19)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound {
            entity: "session",
            id: session_id.into(),
        })?;

    let mut statement = transaction.prepare(
        r#"
        SELECT segment_index, start_sample, end_sample, split_reason, text, raw_text,
          language, diagnostics_json
        FROM app_segments
        WHERE session_id = ?1
        ORDER BY segment_index
        LIMIT ?2 OFFSET ?3
        "#,
    )?;
    let rows = statement.query_map(
        params![session_id, segment_limit + 1, segment_offset],
        |row| {
            Ok((
                row.get::<_, u32>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
            ))
        },
    )?;
    let mut segments = Vec::new();
    for row in rows {
        let (index, start_sample, end_sample, split_reason, text, raw_text, language, diagnostics) =
            row?;
        segments.push(SegmentRecord {
            index,
            start_sample: from_sql_u64(start_sample)?,
            end_sample: from_sql_u64(end_sample)?,
            split_reason: SplitReason::parse(&split_reason)?,
            text,
            raw_text,
            language,
            diagnostics: serde_json::from_str(&diagnostics).map_err(|error| {
                CoreError::Database(rusqlite::Error::FromSqlConversionFailure(
                    diagnostics.len(),
                    rusqlite::types::Type::Text,
                    Box::new(error),
                ))
            })?,
        });
    }
    drop(statement);
    transaction.commit()?;
    let has_more = segments.len() > segment_limit as usize;
    if has_more {
        segments.truncate(segment_limit as usize);
    }
    Ok(SessionSnapshot {
        session_id: session_id.into(),
        state: SessionState::parse(&raw.0)?,
        title: raw.1,
        source_kind: SourceKind::parse(&raw.2)?,
        source_display_name: raw.3,
        model: raw.4,
        model_revision: raw.5,
        language: raw.6,
        detected_languages: parse_string_array(&raw.7, "detected_languages_json")?,
        sample_rate: raw.8,
        started_at: raw.9,
        ended_at: raw.10,
        updated_at: raw.11,
        media_duration_ms: from_sql_u64(raw.12)?,
        total_segments: raw.13,
        recognized_segments: raw.14,
        characters: from_sql_u64(raw.15)?,
        error_code: raw.16,
        error_message: raw.17,
        resume_sample: from_sql_u64(raw.18)?,
        row_version: from_sql_u64(raw.19)?,
        segments,
        next_segment_offset: has_more.then_some(segment_offset + segment_limit),
    })
}

pub(super) fn read_resume_context(
    path: &Path,
    session_id: &str,
) -> Result<ResumeContext, CoreError> {
    let connection = open_reader(path)?;
    let raw = connection
        .query_row(
            r#"
            SELECT state, source_kind, source_path, source_device_id, source_fingerprint,
              model, model_revision, language, config_json, resume_sample, total_segments,
              row_version
            FROM app_sessions WHERE session_id = ?1
            "#,
            [session_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, u32>(10)?,
                    row.get::<_, i64>(11)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound {
            entity: "session",
            id: session_id.into(),
        })?;
    let state = SessionState::parse(&raw.0)?;
    let source_kind = SourceKind::parse(&raw.1)?;
    if state != SessionState::Paused
        && !(state == SessionState::Failed && source_kind == SourceKind::File)
    {
        return Err(CoreError::InvalidState {
            entity: "session",
            expected: "paused or failed file".into(),
            actual: format!("{} {}", state.as_str(), source_kind.as_str()),
        });
    }
    Ok(ResumeContext {
        session_id: session_id.into(),
        state,
        source_kind,
        source_path: raw.2,
        source_device_id: raw.3,
        source_fingerprint: raw.4,
        model: raw.5,
        model_revision: raw.6,
        language: raw.7,
        config: serde_json::from_str(&raw.8).map_err(|error| {
            CoreError::InvalidDatabase(format!("session {session_id} config is invalid: {error}"))
        })?,
        resume_sample: from_sql_u64(raw.9)?,
        next_segment_index: raw.10,
        row_version: from_sql_u64(raw.11)?,
    })
}

pub(super) fn read_history(path: &Path, query: &HistoryQuery) -> Result<HistoryPage, CoreError> {
    let limit = if query.limit == 0 { 50 } else { query.limit };
    if limit > 100
        || query
            .text
            .as_ref()
            .is_some_and(|value| value.trim().is_empty())
    {
        return Err(CoreError::InvalidArgument(
            "history query must use a non-empty search and a limit no greater than 100".into(),
        ));
    }
    let connection = open_reader(path)?;
    let mut parameters = Vec::<rusqlite::types::Value>::new();
    let mut clauses = Vec::new();
    let searched = query.text.is_some();
    if let Some(text) = &query.text {
        clauses.push("app_session_search MATCH ?".to_owned());
        parameters.push(text.clone().into());
    }
    if !query.states.is_empty() {
        clauses.push(format!(
            "s.state IN ({})",
            std::iter::repeat_n("?", query.states.len())
                .collect::<Vec<_>>()
                .join(",")
        ));
        parameters.extend(
            query
                .states
                .iter()
                .map(|state| rusqlite::types::Value::Text(state.as_str().into())),
        );
    }
    if !query.source_kinds.is_empty() {
        clauses.push(format!(
            "s.source_kind IN ({})",
            std::iter::repeat_n("?", query.source_kinds.len())
                .collect::<Vec<_>>()
                .join(",")
        ));
        parameters.extend(
            query
                .source_kinds
                .iter()
                .map(|source_kind| rusqlite::types::Value::Text(source_kind.as_str().into())),
        );
    }
    match (&query.sort, &query.cursor) {
        (
            HistorySort::Newest,
            Some(HistoryCursor::Time {
                started_at,
                session_id,
            }),
        ) => {
            clauses.push("(s.started_at < ? OR (s.started_at = ? AND s.session_id < ?))".into());
            parameters.extend([
                started_at.clone().into(),
                started_at.clone().into(),
                session_id.clone().into(),
            ]);
        }
        (
            HistorySort::Oldest,
            Some(HistoryCursor::Time {
                started_at,
                session_id,
            }),
        ) => {
            clauses.push("(s.started_at > ? OR (s.started_at = ? AND s.session_id > ?))".into());
            parameters.extend([
                started_at.clone().into(),
                started_at.clone().into(),
                session_id.clone().into(),
            ]);
        }
        (
            HistorySort::Longest,
            Some(HistoryCursor::Longest {
                media_duration_ms,
                started_at,
                session_id,
            }),
        ) => {
            clauses.push(
                "(s.media_duration_ms < ? OR (s.media_duration_ms = ? AND (s.started_at < ? OR (s.started_at = ? AND s.session_id < ?))))".into(),
            );
            parameters.extend([
                to_sql_u64(*media_duration_ms)?.into(),
                to_sql_u64(*media_duration_ms)?.into(),
                started_at.clone().into(),
                started_at.clone().into(),
                session_id.clone().into(),
            ]);
        }
        (_, None) => {}
        _ => {
            return Err(CoreError::InvalidArgument(
                "history cursor does not match the selected sort".into(),
            ));
        }
    }
    parameters.push(i64::from(limit + 1).into());
    let from = if searched {
        "app_session_search JOIN app_sessions AS s USING (session_id)"
    } else {
        "app_sessions AS s"
    };
    let where_clause = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };
    let order = match query.sort {
        HistorySort::Newest => "s.started_at DESC, s.session_id DESC",
        HistorySort::Oldest => "s.started_at ASC, s.session_id ASC",
        HistorySort::Longest => "s.media_duration_ms DESC, s.started_at DESC, s.session_id DESC",
    };
    let sql = format!(
        r#"
        SELECT s.session_id, s.state, s.title, s.source_kind, s.source_display_name,
          s.model, s.model_revision, s.language, s.detected_languages_json,
          s.started_at, s.ended_at, s.updated_at, s.media_duration_ms,
          s.total_segments, s.recognized_segments, s.characters, s.error_code,
          s.error_message, s.resume_sample, s.row_version,
          (SELECT text FROM app_segments
             WHERE app_segments.session_id = s.session_id AND text != ''
             ORDER BY segment_index LIMIT 1) AS snippet
        FROM {from} {where_clause}
        ORDER BY {order} LIMIT ?
        "#
    );
    struct HistoryRowData {
        session_id: String,
        state: String,
        title: String,
        source_kind: String,
        source_display_name: String,
        model: String,
        model_revision: Option<String>,
        language: String,
        detected_languages_json: String,
        started_at: String,
        ended_at: Option<String>,
        updated_at: String,
        media_duration_ms: i64,
        total_segments: u32,
        recognized_segments: u32,
        characters: i64,
        error_code: Option<String>,
        error_message: Option<String>,
        resume_sample: i64,
        row_version: i64,
        snippet: Option<String>,
    }
    let mut statement = connection.prepare(&sql)?;
    let rows = statement.query_map(rusqlite::params_from_iter(parameters), |row| {
        Ok(HistoryRowData {
            session_id: row.get(0)?,
            state: row.get(1)?,
            title: row.get(2)?,
            source_kind: row.get(3)?,
            source_display_name: row.get(4)?,
            model: row.get(5)?,
            model_revision: row.get(6)?,
            language: row.get(7)?,
            detected_languages_json: row.get(8)?,
            started_at: row.get(9)?,
            ended_at: row.get(10)?,
            updated_at: row.get(11)?,
            media_duration_ms: row.get(12)?,
            total_segments: row.get(13)?,
            recognized_segments: row.get(14)?,
            characters: row.get(15)?,
            error_code: row.get(16)?,
            error_message: row.get(17)?,
            resume_sample: row.get(18)?,
            row_version: row.get(19)?,
            snippet: row.get(20)?,
        })
    })?;
    let mut result = Vec::new();
    for row in rows {
        let row = row?;
        result.push(SessionSummary {
            session_id: row.session_id,
            state: SessionState::parse(&row.state)?,
            title: row.title,
            source_kind: SourceKind::parse(&row.source_kind)?,
            source_display_name: row.source_display_name,
            model: row.model,
            model_revision: row.model_revision,
            language: row.language,
            detected_languages: parse_string_array(
                &row.detected_languages_json,
                "detected_languages_json",
            )?,
            started_at: row.started_at,
            ended_at: row.ended_at,
            updated_at: row.updated_at,
            media_duration_ms: from_sql_u64(row.media_duration_ms)?,
            total_segments: row.total_segments,
            recognized_segments: row.recognized_segments,
            characters: from_sql_u64(row.characters)?,
            error_code: row.error_code,
            error_message: row.error_message,
            resume_sample: from_sql_u64(row.resume_sample)?,
            snippet: row.snippet,
            row_version: from_sql_u64(row.row_version)?,
        });
    }
    let has_more = result.len() > limit as usize;
    if has_more {
        result.truncate(limit as usize);
    }
    let next_cursor = has_more.then(|| {
        let last = result
            .last()
            .expect("a history page with an extra row has at least one returned row");
        match query.sort {
            HistorySort::Newest | HistorySort::Oldest => HistoryCursor::Time {
                started_at: last.started_at.clone(),
                session_id: last.session_id.clone(),
            },
            HistorySort::Longest => HistoryCursor::Longest {
                media_duration_ms: last.media_duration_ms,
                started_at: last.started_at.clone(),
                session_id: last.session_id.clone(),
            },
        }
    });
    Ok(HistoryPage {
        items: result,
        next_cursor,
    })
}
