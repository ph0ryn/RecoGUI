use super::*;

pub(super) fn initialize_writer(path: &Path) -> Result<Connection, CoreError> {
    let existing = path.metadata().is_ok_and(|metadata| metadata.len() > 0);
    if existing {
        let probe = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        validate_existing_schema(&probe)?;
        verify_integrity(&probe)?;
    }

    let mut connection = Connection::open(path)?;
    configure_writer(&connection)?;
    if !existing {
        connection.execute_batch(SCHEMA)?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.pragma_update(None, "user_version", APPLICATION_SCHEMA_VERSION)?;
        transaction.execute(
            "INSERT INTO app_metadata (key, value) VALUES ('schema_version', ?1)",
            [APPLICATION_SCHEMA_VERSION.to_string()],
        )?;
        transaction.commit()?;
        validate_existing_schema(&connection)?;
        verify_integrity(&connection)?;
    }
    Ok(connection)
}

pub(super) fn configure_writer(connection: &Connection) -> Result<(), CoreError> {
    connection.busy_timeout(BUSY_TIMEOUT)?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "synchronous", "FULL")?;
    Ok(())
}

pub(super) fn open_reader(path: &Path) -> Result<Connection, CoreError> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    connection.busy_timeout(BUSY_TIMEOUT)?;
    connection.pragma_update(None, "foreign_keys", "ON")?;
    connection.pragma_update(None, "query_only", "ON")?;
    Ok(connection)
}

pub(super) fn verify_integrity(connection: &Connection) -> Result<(), CoreError> {
    let foreign_key_failure = connection
        .query_row("PRAGMA foreign_key_check", [], |_| Ok(()))
        .optional()?;
    if foreign_key_failure.is_some() {
        return Err(CoreError::InvalidDatabase(
            "foreign_key_check reported a violation".into(),
        ));
    }
    let result =
        connection.pragma_query_value(None, "integrity_check", |row| row.get::<_, String>(0))?;
    if result != "ok" {
        return Err(CoreError::InvalidDatabase(format!(
            "integrity_check failed: {result}"
        )));
    }
    Ok(())
}

pub(super) fn validate_existing_schema(connection: &Connection) -> Result<(), CoreError> {
    let version =
        connection.pragma_query_value(None, "user_version", |row| row.get::<_, u32>(0))?;
    if version != APPLICATION_SCHEMA_VERSION {
        return Err(CoreError::UnsupportedSchema {
            found: version,
            expected: APPLICATION_SCHEMA_VERSION,
        });
    }

    for (object_type, name) in [
        ("table", "app_metadata"),
        ("table", "app_sessions"),
        ("table", "app_segments"),
        ("table", "app_session_search"),
        ("table", "app_queue_items"),
        ("index", "app_sessions_started_at"),
        ("index", "app_queue_items_position"),
    ] {
        let exists = connection
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = ?1 AND name = ?2 AND sql IS NOT NULL",
                params![object_type, name],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        if exists.is_none() {
            return Err(CoreError::InvalidDatabase(format!(
                "required {object_type} is missing: {name}"
            )));
        }
    }

    validate_columns(connection, "app_metadata", &["key", "value"])?;
    validate_columns(
        connection,
        "app_sessions",
        &[
            "session_id",
            "state",
            "end_reason",
            "title",
            "source_kind",
            "source_display_name",
            "source_fingerprint",
            "source_path",
            "source_device_id",
            "model",
            "model_revision",
            "language",
            "sample_rate",
            "config_json",
            "started_at",
            "ended_at",
            "updated_at",
            "media_duration_ms",
            "total_segments",
            "recognized_segments",
            "characters",
            "error_code",
            "error_message",
            "resume_sample",
            "row_version",
            "detected_languages_json",
        ],
    )?;
    validate_columns(
        connection,
        "app_segments",
        &[
            "session_id",
            "segment_index",
            "start_sample",
            "end_sample",
            "split_reason",
            "text",
            "raw_text",
            "diagnostics_json",
            "language",
        ],
    )?;
    validate_columns(
        connection,
        "app_queue_items",
        &[
            "item_id",
            "position",
            "display_name",
            "source_path",
            "source_fingerprint",
            "state",
            "error_code",
            "error_message",
            "created_at",
            "updated_at",
        ],
    )?;

    let sessions_sql = object_sql(connection, "table", "app_sessions")?;
    for fragment in [
        "'preparing','running','pausing','paused','stopping','completed','stopped','failed','abandoned'",
        "check (resume_sample >= 0)",
        "row_version integer not null default 1",
    ] {
        if !sessions_sql.contains(fragment) {
            return Err(CoreError::InvalidDatabase(format!(
                "app_sessions is missing required constraint: {fragment}"
            )));
        }
    }
    let segments_sql = object_sql(connection, "table", "app_segments")?;
    if !segments_sql.contains("references app_sessions(session_id) on delete cascade")
        || !segments_sql.contains("primary key (session_id, segment_index)")
    {
        return Err(CoreError::InvalidDatabase(
            "app_segments foreign key or primary key differs from schema v5".into(),
        ));
    }
    let fts_sql = object_sql(connection, "table", "app_session_search")?;
    if !fts_sql.contains("using fts5")
        || !fts_sql.contains("session_id unindexed")
        || !fts_sql.contains("tokenize='unicode61'")
    {
        return Err(CoreError::InvalidDatabase(
            "app_session_search is not the schema v5 FTS5 table".into(),
        ));
    }
    let started_index = object_sql(connection, "index", "app_sessions_started_at")?;
    if !started_index.contains("on app_sessions(started_at desc, session_id desc)") {
        return Err(CoreError::InvalidDatabase(
            "app_sessions_started_at has an unexpected definition".into(),
        ));
    }
    let queue_index = object_sql(connection, "index", "app_queue_items_position")?;
    if !queue_index.contains("create unique index")
        || !queue_index.contains("on app_queue_items(position)")
    {
        return Err(CoreError::InvalidDatabase(
            "app_queue_items_position has an unexpected definition".into(),
        ));
    }

    let metadata_version = connection
        .query_row(
            "SELECT value FROM app_metadata WHERE key = 'schema_version'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .ok_or(CoreError::MissingSchemaMetadata)?;
    if metadata_version != APPLICATION_SCHEMA_VERSION.to_string() {
        return Err(CoreError::InvalidDatabase(
            "app_metadata schema_version does not match PRAGMA user_version".into(),
        ));
    }

    if connection
        .query_row(
            r#"
            SELECT session_id FROM app_sessions
            WHERE json_valid(config_json) = 0 OR json_type(config_json) != 'object'
               OR json_valid(detected_languages_json) = 0
               OR json_type(detected_languages_json) != 'array'
               OR EXISTS (
                 SELECT 1 FROM json_each(app_sessions.detected_languages_json)
                 WHERE json_each.type != 'text' OR json_each.value = ''
               )
            LIMIT 1
            "#,
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .is_some()
    {
        return Err(CoreError::InvalidDatabase(
            "app_sessions contains invalid persisted JSON".into(),
        ));
    }
    if connection
        .query_row(
            "SELECT session_id FROM app_segments WHERE json_valid(diagnostics_json) = 0 OR json_type(diagnostics_json) != 'object' LIMIT 1",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .is_some()
    {
        return Err(CoreError::InvalidDatabase(
            "app_segments contains invalid diagnostics JSON".into(),
        ));
    }
    if let Some(value) = connection
        .query_row(
            "SELECT value FROM app_metadata WHERE key = 'selected_model'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        let model: SelectedModel = serde_json::from_str(&value).map_err(|error| {
            CoreError::InvalidDatabase(format!("selected_model metadata is invalid: {error}"))
        })?;
        validate_selected_model(&model).map_err(|error| {
            CoreError::InvalidDatabase(format!("selected_model metadata is invalid: {error}"))
        })?;
    }
    if let Some(value) = connection
        .query_row(
            "SELECT value FROM app_metadata WHERE key = 'queue_revision'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
    {
        value.parse::<u64>().map_err(|_| {
            CoreError::InvalidDatabase("queue_revision metadata is not a u64".into())
        })?;
    }
    connection.query_row(
        "SELECT count(*) FROM app_session_search WHERE app_session_search MATCH 'schema_validation_token'",
        [],
        |_| Ok(()),
    )?;
    Ok(())
}

pub(super) fn validate_columns(
    connection: &Connection,
    table: &'static str,
    expected: &[&str],
) -> Result<(), CoreError> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let actual = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    if actual != expected {
        return Err(CoreError::InvalidDatabase(format!(
            "{table} columns differ from schema v5: {actual:?}"
        )));
    }
    Ok(())
}

pub(super) fn object_sql(
    connection: &Connection,
    object_type: &'static str,
    name: &'static str,
) -> Result<String, CoreError> {
    let sql = connection.query_row(
        "SELECT sql FROM sqlite_master WHERE type = ?1 AND name = ?2",
        params![object_type, name],
        |row| row.get::<_, String>(0),
    )?;
    Ok(sql
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" "))
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS app_metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS app_sessions (
  session_id TEXT PRIMARY KEY,
  state TEXT NOT NULL CHECK (state IN (
    'preparing','running','pausing','paused','stopping','completed','stopped','failed','abandoned'
  )),
  end_reason TEXT,
  title TEXT NOT NULL,
  source_kind TEXT NOT NULL,
  source_display_name TEXT NOT NULL,
  source_fingerprint TEXT,
  source_path TEXT,
  source_device_id TEXT,
  model TEXT NOT NULL,
  model_revision TEXT,
  language TEXT NOT NULL,
  sample_rate INTEGER NOT NULL CHECK (sample_rate > 0),
  config_json TEXT NOT NULL DEFAULT '{}',
  started_at TEXT NOT NULL,
  ended_at TEXT,
  updated_at TEXT NOT NULL,
  media_duration_ms INTEGER NOT NULL DEFAULT 0,
  total_segments INTEGER NOT NULL DEFAULT 0,
  recognized_segments INTEGER NOT NULL DEFAULT 0,
  characters INTEGER NOT NULL DEFAULT 0,
  error_code TEXT,
  error_message TEXT,
  resume_sample INTEGER NOT NULL DEFAULT 0 CHECK (resume_sample >= 0),
  row_version INTEGER NOT NULL DEFAULT 1,
  detected_languages_json TEXT NOT NULL DEFAULT '[]'
);
CREATE INDEX IF NOT EXISTS app_sessions_started_at ON app_sessions(started_at DESC, session_id DESC);
CREATE TABLE IF NOT EXISTS app_segments (
  session_id TEXT NOT NULL REFERENCES app_sessions(session_id) ON DELETE CASCADE,
  segment_index INTEGER NOT NULL CHECK (segment_index >= 0),
  start_sample INTEGER NOT NULL CHECK (start_sample >= 0),
  end_sample INTEGER NOT NULL CHECK (end_sample > start_sample),
  split_reason TEXT NOT NULL,
  text TEXT NOT NULL,
  raw_text TEXT,
  diagnostics_json TEXT NOT NULL DEFAULT '{}',
  language TEXT NOT NULL,
  PRIMARY KEY (session_id, segment_index)
);
CREATE VIRTUAL TABLE IF NOT EXISTS app_session_search USING fts5(
  session_id UNINDEXED, title, text, tokenize='unicode61'
);
CREATE TABLE IF NOT EXISTS app_queue_items (
  item_id TEXT PRIMARY KEY,
  position INTEGER NOT NULL CHECK (position >= 0),
  display_name TEXT NOT NULL,
  source_path TEXT NOT NULL,
  source_fingerprint TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('pending','invalid')),
  error_code TEXT,
  error_message TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS app_queue_items_position ON app_queue_items(position);
"#;
