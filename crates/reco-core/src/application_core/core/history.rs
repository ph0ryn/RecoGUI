use super::*;

impl CoreActor {
    pub(super) async fn history_rename(
        &mut self,
        input: api::HistoryRename,
    ) -> Result<api::SessionSummary, CoreError> {
        let snapshot = self.store.session_snapshot(&input.session_id, 0, 1).await?;
        if !snapshot.state.is_terminal()
            && snapshot.state != SessionState::Paused
            && self
                .active
                .as_ref()
                .is_none_or(|active| active.session_id != input.session_id)
        {
            return Err(CoreError::InvalidState {
                entity: "session",
                expected: "inactive or owned by this interface before renaming".into(),
                actual: "active in another interface".into(),
            });
        }
        let expected = contract::parse_decimal(&input.expected_row_version, "rowVersion")?;
        let receipt = self
            .store
            .rename_session(&input.session_id, expected, input.title)
            .await?;
        if let Some(active) = self.active.as_mut()
            && active.session_id == input.session_id
        {
            active.row_version = receipt.row_version;
        }
        let snapshot = self.store.session_snapshot(&input.session_id, 0, 1).await?;
        let summary = contract::snapshot_summary(&snapshot);
        self.emit(|sequence| api::AppEvent::SessionUpserted {
            sequence,
            session: summary.clone(),
        });
        Ok(summary)
    }

    pub(super) async fn history_delete(
        &mut self,
        input: api::HistoryDelete,
    ) -> Result<(), CoreError> {
        let mut sessions = Vec::with_capacity(input.sessions.len());
        for session in input.sessions {
            if self
                .active
                .as_ref()
                .is_some_and(|active| active.session_id == session.session_id)
            {
                return Err(CoreError::InvalidState {
                    entity: "session",
                    expected: "inactive before deletion".into(),
                    actual: "active".into(),
                });
            }
            sessions.push(DeleteSession {
                session_id: session.session_id,
                expected_row_version: contract::parse_decimal(
                    &session.expected_row_version,
                    "rowVersion",
                )?,
            });
        }
        let session_ids = sessions
            .iter()
            .map(|session| session.session_id.clone())
            .collect::<Vec<_>>();
        self.store.delete_sessions(sessions).await?;
        self.emit(|sequence| api::AppEvent::SessionsDeleted {
            sequence,
            session_ids,
        });
        Ok(())
    }
}

pub(super) async fn query_history(
    store: Store,
    input: api::HistoryQuery,
) -> Result<api::HistoryPage, CoreError> {
    let query = contract::history_query(input)?;
    contract::history_page(store.history(query).await?)
}

pub(super) async fn get_history_detail(
    store: Store,
    input: api::HistoryDetailQuery,
) -> Result<api::SessionDetail, CoreError> {
    if !(1..=500).contains(&input.segment_limit) {
        return Err(CoreError::InvalidArgument(
            "segmentLimit must be between 1 and 500".into(),
        ));
    }
    let snapshot = store
        .session_snapshot(
            input.session_id,
            input.segment_offset,
            u32::from(input.segment_limit),
        )
        .await?;
    if let Some(expected) = input.expected_row_version {
        let expected = contract::parse_decimal(&expected, "rowVersion")?;
        if expected != snapshot.row_version {
            return Err(CoreError::StaleVersion {
                entity: "session",
                expected,
                actual: snapshot.row_version,
            });
        }
    }
    Ok(contract::detail(snapshot))
}
