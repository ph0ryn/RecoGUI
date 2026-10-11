use std::{ffi::OsString, io::Write, path::PathBuf, sync::Arc};

use tokio::sync::mpsc;

use crate::{
    api_types as api,
    app_events::EventSink,
    application_core::{ApplicationCore, ApplicationCoreConfig, domain::LifecycleStopReason},
    paths::AppPaths,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub const HELP: &str = "RecoGUI CLI

Usage:
  reco-cli transcribe FILE... [--model GGUF_FILENAME] [--language LANGUAGE]
                      [--export FORMAT --output PATH]
  reco-cli export SESSION_ID... --format FORMAT --output PATH
  reco-cli history

Formats: txt, timestampedTxt, markdown, json, srt, vtt
Multiple sessions are exported as a ZIP archive.
Transcriptions use the GUI's history and selected model. Session IDs go to stdout.
The GUI and CLI can run concurrently. llama-server stops when processing finishes.
";

struct Export {
    format: api::ExportFormat,
    destination: PathBuf,
}

enum Command {
    Transcribe {
        files: Vec<PathBuf>,
        model: Option<String>,
        language: Option<String>,
        export: Option<Export>,
    },
    Export {
        session_ids: Vec<String>,
        output: Export,
    },
    History,
}

fn parse(arguments: Vec<OsString>) -> Result<Option<Command>> {
    if arguments.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(None);
    }
    let mut arguments = arguments.into_iter();
    let command = arguments.next().ok_or("a command is required")?;
    if command == "history" {
        if arguments.next().is_some() {
            return Err("history does not accept arguments".into());
        }
        return Ok(Some(Command::History));
    }
    let transcribe = command == "transcribe";
    if !transcribe && command != "export" {
        return Err(format!("unknown command: {}; use --help", command.display()).into());
    }
    let mut inputs = Vec::new();
    let mut model = None;
    let mut language = None;
    let mut format = None;
    let mut destination = None;
    while let Some(argument) = arguments.next() {
        if argument == "--" {
            inputs.extend(arguments);
            break;
        }
        let option = argument.to_str().unwrap_or("");
        match option {
            "--model" if transcribe => set_option(&mut model, &mut arguments, option)?,
            "--language" if transcribe => set_option(&mut language, &mut arguments, option)?,
            "--export" if transcribe => set_option(&mut format, &mut arguments, option)?,
            "--format" if !transcribe => set_option(&mut format, &mut arguments, option)?,
            "--output" => {
                if destination.is_some() {
                    return Err("--output was specified twice".into());
                }
                destination = Some(PathBuf::from(
                    arguments.next().ok_or("--output requires a path")?,
                ));
            }
            value if value.starts_with('-') => {
                return Err(format!("unknown option: {value}").into());
            }
            _ => inputs.push(argument),
        }
    }
    if inputs.is_empty() {
        return Err("at least one file or session ID is required".into());
    }
    let output = match (format, destination) {
        (None, None) => None,
        (Some(format), Some(destination)) => Some(Export {
            format: match format.as_str() {
                "txt" => api::ExportFormat::Txt,
                "timestampedTxt" => api::ExportFormat::TimestampedTxt,
                "markdown" => api::ExportFormat::Markdown,
                "json" => api::ExportFormat::Json,
                "srt" => api::ExportFormat::Srt,
                "vtt" => api::ExportFormat::Vtt,
                _ => return Err(format!("unsupported export format: {format}").into()),
            },
            destination,
        }),
        _ => return Err("export requires both a format and --output".into()),
    };
    Ok(Some(if transcribe {
        Command::Transcribe {
            files: inputs.into_iter().map(PathBuf::from).collect(),
            model,
            language,
            export: output,
        }
    } else {
        Command::Export {
            session_ids: inputs
                .into_iter()
                .map(|input| input.into_string().map_err(|_| "session ID is not UTF-8"))
                .collect::<std::result::Result<_, _>>()?,
            output: output.ok_or("export requires --format and --output")?,
        }
    }))
}

fn set_option(
    target: &mut Option<String>,
    arguments: &mut impl Iterator<Item = OsString>,
    option: &str,
) -> Result<()> {
    if target.is_some() {
        return Err(format!("{option} was specified twice").into());
    }
    let value = arguments
        .next()
        .ok_or_else(|| format!("{option} requires a value"))?
        .into_string()
        .map_err(|_| format!("{option} requires a UTF-8 value"))?;
    if value.is_empty() || value.starts_with('-') {
        return Err(format!("{option} requires a value").into());
    }
    *target = Some(value);
    Ok(())
}

struct CliEvents(mpsc::UnboundedSender<api::AppEvent>);

impl EventSink for CliEvents {
    fn emit(&self, event: api::AppEvent) {
        if matches!(
            event,
            api::AppEvent::SessionUpserted { .. }
                | api::AppEvent::ExportFinished { .. }
                | api::AppEvent::NotificationError { .. }
        ) {
            let _ = self.0.send(event);
        }
    }
}

pub fn run(arguments: Vec<OsString>) -> Result<()> {
    let Some(command) = parse(arguments)? else {
        std::io::stdout().lock().write_all(HELP.as_bytes())?;
        return Ok(());
    };
    let paths = AppPaths::resolve_cli()?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async move {
            let (sender, mut events) = mpsc::unbounded_channel();
            let core = ApplicationCore::start(
                ApplicationCoreConfig {
                    database_path: paths.database,
                    vad_asset: paths.vad_asset,
                },
                Arc::new(CliEvents(sender)),
            )
            .await?;
            let result = tokio::select! {
                result = execute(&core, &mut events, command) => result,
                signal = tokio::signal::ctrl_c() => {
                    match signal {
                        Ok(()) => Err("interrupted".into()),
                        Err(error) => Err(error.into()),
                    }
                }
            };
            let shutdown = core.shutdown(LifecycleStopReason::AppQuit).await;
            if let Err(error) = shutdown {
                return Err(format!("shutdown failed: {error}; command result: {result:?}").into());
            }
            result
        })
}

async fn execute(
    core: &ApplicationCore,
    events: &mut mpsc::UnboundedReceiver<api::AppEvent>,
    command: Command,
) -> Result<()> {
    match command {
        Command::History => {
            let mut cursor = None;
            let mut sessions = Vec::new();
            loop {
                let page = core
                    .history(api::HistoryQuery {
                        cursor,
                        query: None,
                        statuses: vec![],
                        input_kinds: vec![],
                        sort: api::HistorySort::Newest,
                        limit: 100,
                    })
                    .await?;
                sessions.extend(page.items);
                cursor = page.next_cursor;
                if cursor.is_none() {
                    break;
                }
            }
            serde_json::to_writer_pretty(std::io::stdout().lock(), &sessions)?;
            std::io::stdout().lock().write_all(b"\n")?;
        }
        Command::Export {
            session_ids,
            output,
        } => {
            export(core, events, session_ids, output).await?;
        }
        Command::Transcribe {
            files,
            model,
            language,
            export: output,
        } => {
            let catalog = core.model_list().await?;
            if let Some(file_name) = model {
                let matches: Vec<_> = catalog
                    .models
                    .into_iter()
                    .filter(|model| model.reference.file_name.as_deref() == Some(&file_name))
                    .collect();
                if matches.len() != 1 {
                    return Err(format!(
                        "--model must match exactly one cached GGUF: {file_name} ({} matches)",
                        matches.len()
                    )
                    .into());
                }
                core.model_select(matches.into_iter().next().unwrap().reference)
                    .await?;
            } else if catalog.state.status != api::ModelStatus::Ready {
                return Err(
                    "select a cached model with --model GGUF_FILENAME or in the GUI first".into(),
                );
            }
            let mut session_ids = Vec::with_capacity(files.len());
            for file in files {
                let id = core.start_file(file, language.clone()).await?;
                loop {
                    match events
                        .recv()
                        .await
                        .ok_or("application event stream closed")?
                    {
                        api::AppEvent::SessionUpserted { session, .. } if session.id == id => {
                            match session.status {
                                api::SessionStatus::Completed => {
                                    writeln!(std::io::stdout().lock(), "{}", session.id)?;
                                    session_ids.push(session.id);
                                    break;
                                }
                                api::SessionStatus::Failed => {
                                    return Err(session
                                        .error
                                        .ok_or("failed session has no error")?
                                        .message
                                        .into());
                                }
                                _ => {}
                            }
                        }
                        api::AppEvent::NotificationError { error, .. } => {
                            return Err(error.message.into());
                        }
                        _ => {}
                    }
                }
            }
            if let Some(output) = output {
                export(core, events, session_ids, output).await?;
            }
        }
    }
    Ok(())
}

async fn export(
    core: &ApplicationCore,
    events: &mut mpsc::UnboundedReceiver<api::AppEvent>,
    session_ids: Vec<String>,
    output: Export,
) -> Result<()> {
    let operation_id = core
        .export_start(
            api::ExportStart {
                session_ids,
                format: output.format,
            },
            output.destination,
        )
        .await?
        .operation_id
        .ok_or("export did not start")?;
    loop {
        if let api::AppEvent::ExportFinished { result, .. } = events
            .recv()
            .await
            .ok_or("application event stream closed")?
            && result.operation_id == operation_id
        {
            if result.canceled {
                return Err("export was canceled".into());
            }
            if !result.failures.is_empty() {
                return Err(result
                    .failures
                    .into_iter()
                    .map(|failure| failure.error.message)
                    .collect::<Vec<_>>()
                    .join("\n")
                    .into());
            }
            return Ok(());
        }
    }
}
