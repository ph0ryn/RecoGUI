use super::*;

pub(super) fn validate_new_session(session: &NewSession) -> Result<(), CoreError> {
    for (name, value) in [
        ("session ID", session.session_id.as_str()),
        ("title", session.title.trim()),
        ("source display name", session.source_display_name.trim()),
        ("model", session.model.trim()),
    ] {
        if value.is_empty() {
            return Err(CoreError::InvalidArgument(format!(
                "{name} must not be empty"
            )));
        }
    }
    if session.title.chars().count() > 200 {
        return Err(CoreError::InvalidArgument(
            "session title must not exceed 200 characters".into(),
        ));
    }
    if !session.config.is_object() {
        return Err(CoreError::InvalidArgument(
            "session config must be a JSON object".into(),
        ));
    }
    if session.source_kind == SourceKind::File
        && (session.source_path.as_deref().is_none_or(str::is_empty)
            || session
                .source_fingerprint
                .as_deref()
                .is_none_or(str::is_empty))
    {
        return Err(CoreError::InvalidArgument(
            "file sessions require a private path and fingerprint".into(),
        ));
    }
    Ok(())
}

pub(super) fn create_session(
    connection: &mut Connection,
    session: NewSession,
) -> Result<SessionMutationReceipt, CoreError> {
    validate_new_session(&session)?;
    let config = serde_json::to_string(&session.config)
        .map_err(|error| CoreError::InvalidArgument(error.to_string()))?;
    let language = session.language.as_deref().unwrap_or("Auto");
    let now = utc_now()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute(
        r#"
        INSERT INTO app_sessions (
          session_id, state, title, source_kind, source_display_name,
          source_fingerprint, source_path, source_device_id,
          model, model_revision, language, sample_rate,
          config_json, started_at, updated_at
        ) VALUES (
          ?1, 'preparing', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13
        )
        "#,
        params![
            session.session_id,
            session.title,
            session.source_kind.as_str(),
            session.source_display_name,
            session.source_fingerprint,
            session.source_path,
            session.source_device_id,
            session.model,
            session.model_revision,
            language,
            NORMALIZED_SAMPLE_RATE,
            config,
            now,
        ],
    )?;
    update_search(&transaction, &session.session_id)?;
    let receipt = mutation_receipt(&transaction, &session.session_id)?;
    transaction.commit()?;
    Ok(receipt)
}

pub(super) fn apply_session_operation(
    connection: &mut Connection,
    session_id: &str,
    expected_row_version: u64,
    operation: SessionOperation,
) -> Result<SessionMutationReceipt, CoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (current_state, current_version, source_kind) =
        current_session_identity(&transaction, session_id)?;
    if current_version != expected_row_version {
        return Err(CoreError::StaleVersion {
            entity: "session",
            expected: expected_row_version,
            actual: current_version,
        });
    }
    let (allowed_states, next_state, end_reason, error_code, error_message, resume_sample) =
        match operation {
            SessionOperation::StartRunning => (
                vec![SessionState::Preparing],
                SessionState::Running,
                None,
                None,
                None,
                None,
            ),
            SessionOperation::BeginPause => (
                vec![SessionState::Preparing, SessionState::Running],
                SessionState::Pausing,
                None,
                None,
                None,
                None,
            ),
            SessionOperation::CommitPaused { resume_sample } => (
                vec![SessionState::Pausing],
                SessionState::Paused,
                Some("userPause".to_owned()),
                None,
                None,
                Some(resume_sample),
            ),
            SessionOperation::BeginStop => (
                vec![SessionState::Running],
                SessionState::Stopping,
                None,
                None,
                None,
                None,
            ),
            SessionOperation::BeginStopPreparing => (
                vec![SessionState::Preparing],
                SessionState::Stopping,
                None,
                None,
                None,
                None,
            ),
            SessionOperation::CompleteRunning => (
                vec![SessionState::Running],
                SessionState::Completed,
                Some("endOfInput".to_owned()),
                None,
                None,
                None,
            ),
            SessionOperation::CompleteStopping => (
                vec![SessionState::Stopping],
                terminal_state_for_stop(source_kind),
                Some("userStop".to_owned()),
                None,
                None,
                None,
            ),
            SessionOperation::StopPaused => (
                vec![SessionState::Paused],
                terminal_state_for_stop(source_kind),
                Some("userStop".to_owned()),
                None,
                None,
                None,
            ),
            SessionOperation::CompleteLifecycleStop { reason } => (
                vec![SessionState::Stopping, SessionState::Paused],
                SessionState::Stopped,
                Some(reason.as_str().to_owned()),
                None,
                None,
                None,
            ),
            SessionOperation::ResumePaused => (
                vec![SessionState::Paused],
                SessionState::Preparing,
                None,
                None,
                None,
                None,
            ),
            SessionOperation::RetryFailed => {
                if source_kind != SourceKind::File {
                    return Err(CoreError::InvalidState {
                        entity: "session",
                        expected: "failed file session".into(),
                        actual: format!("{} {}", current_state.as_str(), source_kind.as_str()),
                    });
                }
                (
                    vec![SessionState::Failed],
                    SessionState::Preparing,
                    None,
                    None,
                    None,
                    None,
                )
            }
            SessionOperation::Fail { code, message } => (
                vec![
                    SessionState::Preparing,
                    SessionState::Running,
                    SessionState::Pausing,
                    SessionState::Stopping,
                ],
                SessionState::Failed,
                Some(code.clone()),
                Some(code),
                Some(message),
                None,
            ),
        };
    if !allowed_states.contains(&current_state) {
        return Err(CoreError::InvalidState {
            entity: "session",
            expected: allowed_states
                .iter()
                .map(|state| state.as_str())
                .collect::<Vec<_>>()
                .join(" or "),
            actual: current_state.as_str().into(),
        });
    }
    let now = utc_now()?;
    let resume_sample = resume_sample.map(to_sql_u64).transpose()?;
    transaction.execute(
        r#"
        UPDATE app_sessions
        SET state = ?1,
            end_reason = ?2,
            error_code = ?3,
            error_message = ?4,
            resume_sample = CASE
              WHEN ?10 THEN MAX(
                resume_sample,
                COALESCE((SELECT MAX(end_sample) FROM app_segments WHERE app_segments.session_id = app_sessions.session_id), 0)
              )
              ELSE COALESCE(?5, resume_sample)
            END,
            ended_at = CASE WHEN ?6 THEN ?7 ELSE NULL END,
            updated_at = ?7,
            row_version = row_version + 1
        WHERE session_id = ?8 AND row_version = ?9
        "#,
        params![
            next_state.as_str(),
            end_reason,
            error_code,
            error_message,
            resume_sample,
            next_state.is_terminal(),
            now,
            session_id,
            to_sql_u64(expected_row_version)?,
            next_state == SessionState::Failed,
        ],
    )?;
    if next_state.is_terminal() || next_state == SessionState::Paused {
        update_search(&transaction, session_id)?;
    }
    let receipt = mutation_receipt(&transaction, session_id)?;
    transaction.commit()?;
    Ok(receipt)
}

pub(super) fn append_segment(
    connection: &mut Connection,
    session_id: &str,
    expected_row_version: u64,
    segment: &NewSegment,
) -> Result<SegmentMutationReceipt, CoreError> {
    segment.validate()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (state, current_version) = current_state(&transaction, session_id)?;
    if current_version != expected_row_version {
        return Err(CoreError::StaleVersion {
            entity: "session",
            expected: expected_row_version,
            actual: current_version,
        });
    }
    if !matches!(
        state,
        SessionState::Preparing
            | SessionState::Running
            | SessionState::Pausing
            | SessionState::Stopping
    ) {
        return Err(CoreError::InvalidState {
            entity: "session",
            expected: "writable".into(),
            actual: state.as_str().into(),
        });
    }
    let expected_index = transaction.query_row(
        "SELECT total_segments FROM app_sessions WHERE session_id = ?1",
        [session_id],
        |row| row.get::<_, u32>(0),
    )?;
    if segment.index != expected_index {
        return Err(CoreError::InvalidArgument(format!(
            "segment index must be contiguous: expected {expected_index}, received {}",
            segment.index
        )));
    }

    let diagnostics = serde_json::to_string(segment)
        .map_err(|error| CoreError::InvalidArgument(error.to_string()))?;
    transaction.execute(
        r#"
        INSERT INTO app_segments (
          session_id, segment_index, start_sample, end_sample, split_reason,
          text, raw_text, language, diagnostics_json
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        "#,
        params![
            session_id,
            segment.index,
            to_sql_u64(segment.start_sample)?,
            to_sql_u64(segment.end_sample)?,
            segment.split_reason.as_str(),
            segment.text,
            segment.raw_text,
            segment.language,
            diagnostics,
        ],
    )?;

    let mut detected_languages: Vec<String> = transaction
        .query_row(
            "SELECT detected_languages_json FROM app_sessions WHERE session_id = ?1",
            [session_id],
            |row| row.get::<_, String>(0),
        )
        .ok()
        .and_then(|value| serde_json::from_str(&value).ok())
        .unwrap_or_default();
    if !detected_languages
        .iter()
        .any(|value| value == &segment.language)
    {
        detected_languages.push(segment.language.clone());
    }
    let detected_languages = serde_json::to_string(&detected_languages)
        .map_err(|error| CoreError::InvalidArgument(error.to_string()))?;
    let now = utc_now()?;

    transaction.execute(
        r#"
        UPDATE app_sessions
        SET total_segments = total_segments + 1,
            recognized_segments = recognized_segments + CASE WHEN ?1 != '' THEN 1 ELSE 0 END,
            characters = characters + length(?1),
            media_duration_ms = MAX(media_duration_ms, CAST(?2 * 1000 / sample_rate AS INTEGER)),
            detected_languages_json = ?3,
            updated_at = ?4,
            row_version = row_version + 1
        WHERE session_id = ?5 AND row_version = ?6
        "#,
        params![
            segment.text,
            to_sql_u64(segment.end_sample)?,
            detected_languages,
            now,
            session_id,
            to_sql_u64(expected_row_version)?,
        ],
    )?;
    let receipt = segment_receipt(&transaction, session_id, segment)?;
    transaction.commit()?;
    Ok(receipt)
}

pub(super) fn recover_startup(connection: &mut Connection) -> Result<usize, CoreError> {
    let now = utc_now()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let session_ids = {
        let mut statement = transaction.prepare(
            "SELECT session_id FROM app_sessions WHERE state IN ('preparing','running','pausing','stopping')",
        )?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?
    };
    transaction.execute(
        r#"
        UPDATE app_sessions
        SET state = 'abandoned', end_reason = 'hostRestart', error_code = 'hostRestart',
            error_message = 'The previous application process ended before the session reached a durable terminal state',
            ended_at = ?1, updated_at = ?1, row_version = row_version + 1
        WHERE state IN ('preparing','running','pausing','stopping')
        "#,
        [&now],
    )?;
    for session_id in &session_ids {
        update_search(&transaction, session_id)?;
    }
    transaction.commit()?;
    Ok(session_ids.len())
}
