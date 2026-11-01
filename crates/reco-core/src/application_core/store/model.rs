use super::*;

pub(super) fn validate_selected_model(model: &SelectedModel) -> Result<(), CoreError> {
    if model.repo_id.trim().is_empty()
        || model.revision.trim().is_empty()
        || model
            .file_name
            .as_deref()
            .is_some_and(|value| value.trim().is_empty())
    {
        return Err(CoreError::InvalidArgument(
            "model repository and revision must not be empty".into(),
        ));
    }
    Ok(())
}

pub(super) fn set_selected_model(
    connection: &mut Connection,
    model: &SelectedModel,
) -> Result<(), CoreError> {
    validate_selected_model(model)?;
    let value = serde_json::to_string(model)
        .map_err(|error| CoreError::InvalidArgument(error.to_string()))?;
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    transaction.execute(
        "INSERT OR REPLACE INTO app_metadata (key, value) VALUES ('selected_model', ?1)",
        [value],
    )?;
    transaction.commit()?;
    Ok(())
}

pub(super) fn read_selected_model(path: &Path) -> Result<Option<SelectedModel>, CoreError> {
    let connection = open_reader(path)?;
    let value = connection
        .query_row(
            "SELECT value FROM app_metadata WHERE key = 'selected_model'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    value
        .map(|value| {
            serde_json::from_str(&value).map_err(|error| {
                CoreError::InvalidDatabase(format!("selected_model metadata is invalid: {error}"))
            })
        })
        .transpose()
}
