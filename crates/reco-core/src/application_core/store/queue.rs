use super::*;

pub(super) fn queue_revision(connection: &Connection) -> Result<u64, CoreError> {
    let value = connection
        .query_row(
            "SELECT value FROM app_metadata WHERE key = 'queue_revision'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    value.map_or(Ok(0), |value| {
        value
            .parse()
            .map_err(|_| CoreError::InvalidDatabase("queue_revision metadata is not a u64".into()))
    })
}

pub(super) fn increment_queue_revision(transaction: &Transaction<'_>) -> Result<u64, CoreError> {
    let revision = queue_revision(transaction)?.checked_add(1).ok_or_else(|| {
        CoreError::InvalidDatabase("queue_revision reached its maximum value".into())
    })?;
    transaction.execute(
        "INSERT OR REPLACE INTO app_metadata (key, value) VALUES ('queue_revision', ?1)",
        [revision.to_string()],
    )?;
    Ok(revision)
}

pub(super) fn queue_snapshot_from(connection: &Connection) -> Result<QueueSnapshot, CoreError> {
    let revision = queue_revision(connection)?;
    let mut statement = connection.prepare(
        r#"
        SELECT item_id, display_name, state, error_code, error_message, created_at, updated_at
        FROM app_queue_items ORDER BY position, item_id
        "#,
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, String>(5)?,
            row.get::<_, String>(6)?,
        ))
    })?;
    let mut items = Vec::new();
    for row in rows {
        let (item_id, display_name, state, error_code, error_message, added_at, updated_at) = row?;
        items.push(QueueItem {
            item_id,
            display_name,
            state: QueueItemState::parse(&state)?,
            error_code,
            error_message,
            added_at,
            updated_at,
        });
    }
    Ok(QueueSnapshot { revision, items })
}

pub(super) fn read_next_pending_queue_source(
    path: &Path,
) -> Result<Option<PendingQueueSource>, CoreError> {
    let connection = open_reader(path)?;
    connection
        .query_row(
            r#"
            SELECT item_id, display_name, source_path, source_fingerprint
            FROM app_queue_items
            WHERE state = 'pending'
            ORDER BY position, item_id
            LIMIT 1
            "#,
            [],
            |row| {
                Ok(PendingQueueSource {
                    item_id: row.get(0)?,
                    display_name: row.get(1)?,
                    source_path: row.get(2)?,
                    source_fingerprint: row.get(3)?,
                })
            },
        )
        .optional()
        .map_err(CoreError::from)
}

pub(super) fn enqueue(
    connection: &mut Connection,
    items: &[NewQueueItem],
) -> Result<QueueSnapshot, CoreError> {
    if items.is_empty() {
        return queue_snapshot_from(connection);
    }
    let mut identifiers = std::collections::HashSet::new();
    for item in items {
        if !identifiers.insert(item.item_id.as_str())
            || [
                item.item_id.as_str(),
                item.display_name.as_str(),
                item.source_path.as_str(),
                item.source_fingerprint.as_str(),
            ]
            .iter()
            .any(|value| value.trim().is_empty())
        {
            return Err(CoreError::InvalidArgument(
                "queue items require unique IDs and complete private source metadata".into(),
            ));
        }
    }
    let now = utc_now()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let next_position = transaction.query_row(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM app_queue_items",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    let next_position = from_sql_u64(next_position)?;
    for (offset, item) in items.iter().enumerate() {
        transaction.execute(
            r#"
            INSERT INTO app_queue_items (
              item_id, position, display_name, source_path, source_fingerprint,
              state, created_at, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, 'pending', ?6, ?6)
            "#,
            params![
                item.item_id,
                to_sql_u64(next_position + offset as u64)?,
                item.display_name,
                item.source_path,
                item.source_fingerprint,
                now,
            ],
        )?;
    }
    increment_queue_revision(&transaction)?;
    let snapshot = queue_snapshot_from(&transaction)?;
    transaction.commit()?;
    Ok(snapshot)
}

pub(super) fn reorder_queue(
    connection: &mut Connection,
    item_ids: &[String],
    expected_revision: u64,
) -> Result<QueueSnapshot, CoreError> {
    let requested: std::collections::HashSet<_> = item_ids.iter().collect();
    if requested.len() != item_ids.len() {
        return Err(CoreError::InvalidArgument(
            "queue order contains duplicate item IDs".into(),
        ));
    }
    let now = utc_now()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current_revision = queue_revision(&transaction)?;
    if current_revision != expected_revision {
        return Err(CoreError::StaleVersion {
            entity: "queue",
            expected: expected_revision,
            actual: current_revision,
        });
    }
    let current = {
        let mut statement = transaction.prepare("SELECT item_id FROM app_queue_items")?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<std::collections::HashSet<_>, _>>()?
    };
    if requested != current.iter().collect() {
        return Err(CoreError::InvalidArgument(
            "queue order must contain every current item exactly once".into(),
        ));
    }
    let offset = transaction.query_row(
        "SELECT COALESCE(MAX(position), -1) + COUNT(*) + 1 FROM app_queue_items",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    transaction.execute(
        "UPDATE app_queue_items SET position = position + ?1",
        [offset],
    )?;
    for (position, item_id) in item_ids.iter().enumerate() {
        transaction.execute(
            "UPDATE app_queue_items SET position = ?1, updated_at = ?2 WHERE item_id = ?3",
            params![to_sql_u64(position as u64)?, now, item_id],
        )?;
    }
    increment_queue_revision(&transaction)?;
    let snapshot = queue_snapshot_from(&transaction)?;
    transaction.commit()?;
    Ok(snapshot)
}

pub(super) fn remove_queue_item(
    connection: &mut Connection,
    item_id: &str,
    expected_revision: u64,
) -> Result<QueueSnapshot, CoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    require_queue_revision(&transaction, expected_revision)?;
    if transaction.execute("DELETE FROM app_queue_items WHERE item_id = ?1", [item_id])? == 0 {
        return Err(CoreError::NotFound {
            entity: "queue item",
            id: item_id.into(),
        });
    }
    increment_queue_revision(&transaction)?;
    let snapshot = queue_snapshot_from(&transaction)?;
    transaction.commit()?;
    Ok(snapshot)
}

pub(super) fn clear_queue(
    connection: &mut Connection,
    expected_revision: u64,
) -> Result<QueueSnapshot, CoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    require_queue_revision(&transaction, expected_revision)?;
    if transaction.execute("DELETE FROM app_queue_items", [])? > 0 {
        increment_queue_revision(&transaction)?;
    }
    let snapshot = queue_snapshot_from(&transaction)?;
    transaction.commit()?;
    Ok(snapshot)
}

pub(super) fn require_queue_revision(
    transaction: &Transaction<'_>,
    expected_revision: u64,
) -> Result<(), CoreError> {
    let actual = queue_revision(transaction)?;
    if actual != expected_revision {
        return Err(CoreError::StaleVersion {
            entity: "queue",
            expected: expected_revision,
            actual,
        });
    }
    Ok(())
}

pub(super) fn invalidate_queue_item(
    connection: &mut Connection,
    item_id: &str,
    code: &str,
    message: &str,
) -> Result<QueueSnapshot, CoreError> {
    if code.trim().is_empty() || message.trim().is_empty() {
        return Err(CoreError::InvalidArgument(
            "queue failure code and message must not be empty".into(),
        ));
    }
    let now = utc_now()?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if transaction.execute(
        "UPDATE app_queue_items SET state = 'invalid', error_code = ?1, error_message = ?2, updated_at = ?3 WHERE item_id = ?4",
        params![code, message, now, item_id],
    )? == 0
    {
        return Err(CoreError::NotFound {
            entity: "queue item",
            id: item_id.into(),
        });
    }
    increment_queue_revision(&transaction)?;
    let snapshot = queue_snapshot_from(&transaction)?;
    transaction.commit()?;
    Ok(snapshot)
}

pub(super) fn claim_queue_item(
    connection: &mut Connection,
    item_id: &str,
    mut session: NewSession,
) -> Result<SessionMutationReceipt, CoreError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let item = transaction
        .query_row(
            "SELECT display_name, source_path, source_fingerprint, state FROM app_queue_items WHERE item_id = ?1",
            [item_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| CoreError::NotFound {
            entity: "queue item",
            id: item_id.into(),
        })?;
    if item.3 != QueueItemState::Pending.as_str() {
        return Err(CoreError::InvalidState {
            entity: "queue item",
            expected: QueueItemState::Pending.as_str().into(),
            actual: item.3,
        });
    }
    session.source_kind = SourceKind::File;
    session.source_display_name = item.0;
    session.source_path = Some(item.1);
    session.source_fingerprint = Some(item.2);
    session.source_device_id = None;
    validate_new_session(&session)?;
    let now = utc_now()?;
    let config = serde_json::to_string(&session.config)
        .map_err(|error| CoreError::InvalidArgument(error.to_string()))?;
    transaction.execute(
        r#"
        INSERT INTO app_sessions (
          session_id, state, title, source_kind, source_display_name,
          source_fingerprint, source_path, source_device_id,
          model, model_revision, language, sample_rate, config_json, started_at, updated_at
        ) VALUES (?1, 'preparing', ?2, 'file', ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10, ?11, ?11)
        "#,
        params![
            session.session_id,
            session.title,
            session.source_display_name,
            session.source_fingerprint,
            session.source_path,
            session.model,
            session.model_revision,
            session.language.as_deref().unwrap_or("Auto"),
            NORMALIZED_SAMPLE_RATE,
            config,
            now,
        ],
    )?;
    transaction.execute("DELETE FROM app_queue_items WHERE item_id = ?1", [item_id])?;
    increment_queue_revision(&transaction)?;
    update_search(&transaction, &session.session_id)?;
    let receipt = mutation_receipt(&transaction, &session.session_id)?;
    transaction.commit()?;
    Ok(receipt)
}
