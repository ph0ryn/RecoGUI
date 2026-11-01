use std::{
    num::NonZeroU32,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use llama_cpp_2::{
    context::{LlamaContext, params::LlamaContextParams},
    llama_backend::LlamaBackend,
    llama_batch::LlamaBatch,
    model::{LlamaModel, params::LlamaModelParams},
    mtmd::{MtmdBitmap, MtmdContext, MtmdContextParams, MtmdInputText, mtmd_default_marker},
    sampling::LlamaSampler,
};
use self_cell::self_cell;

use super::{model_catalog::ModelFiles, types::WorkerTranscriptionConfig};
use crate::application_core::{domain::NORMALIZED_SAMPLE_RATE, error::CoreError};

const CONTEXT_SIZE: u32 = 8192;
const BATCH_SIZE: u32 = 512;

// llama.cpp initialization is process-global. Keep it alive for all engine instances;
// models and their GPU allocations are still released on unload/shutdown.
fn backend() -> Result<&'static LlamaBackend, CoreError> {
    static BACKEND: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();
    BACKEND
        .get_or_init(|| LlamaBackend::init().map_err(|error| error.to_string()))
        .as_ref()
        .map_err(|error| {
            CoreError::WorkerUnavailable(format!("llama.cpp initialization failed: {error}"))
        })
}

self_cell! {
    // Keeps the persistent context borrowing its model without unsafe lifetime casts.
    struct ModelContext {
        owner: LlamaModel,
        #[covariant]
        dependent: LlamaContext,
    }
}

pub(super) struct TranscriptionOutput {
    pub text: String,
    pub language: String,
    pub generation_tokens: u32,
    pub prompt_tokens: u32,
    pub token_limit_reached: bool,
}

pub(super) struct NativeModel {
    // MTMD retains the model's vocabulary pointer: drop it before ModelContext.
    projector: MtmdContext,
    model: ModelContext,
    closed: Arc<AtomicBool>,
}

impl NativeModel {
    pub fn load(files: &ModelFiles, closed: Arc<AtomicBool>) -> Result<Self, CoreError> {
        ensure_open(&closed)?;
        // The upstream debug build asserts that this path exists instead of returning an error.
        std::fs::metadata(&files.model)?;
        std::fs::metadata(&files.projector)?;
        let backend = backend()?;
        let loading_closed = closed.clone();
        let params = LlamaModelParams::default()
            .with_n_gpu_layers(u32::MAX)
            .with_progress_callback(move |_| !loading_closed.load(Ordering::Acquire));
        let result = LlamaModel::load_from_file(backend, &files.model, &params);
        ensure_open(&closed)?;
        let model = result.map_err(|error| {
            CoreError::WorkerUnavailable(format!(
                "could not load ASR GGUF {}: {error}",
                files.model.display()
            ))
        })?;
        let threads = std::thread::available_parallelism()?.get().min(8) as i32;
        let projector_path = files.projector.to_str().ok_or_else(|| {
            CoreError::WorkerUnavailable("ASR projector path is not UTF-8".into())
        })?;
        let result = MtmdContext::init_from_file(
            projector_path,
            &model,
            &MtmdContextParams {
                use_gpu: true,
                n_threads: threads,
                ..MtmdContextParams::default()
            },
        );
        ensure_open(&closed)?;
        let projector = result.map_err(|error| {
            CoreError::WorkerUnavailable(format!(
                "could not load ASR projector GGUF {}: {error}",
                files.projector.display()
            ))
        })?;
        if !projector.support_audio()
            || projector.get_audio_sample_rate() != Some(NORMALIZED_SAMPLE_RATE)
        {
            return Err(CoreError::WorkerUnavailable(
                "ASR projector must support 16 kHz audio input".into(),
            ));
        }
        // Construct the dependent context only after MTMD validation. On failure the
        // projector must be dropped before its model, including this construction path.
        let context_params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(CONTEXT_SIZE))
            .with_n_batch(BATCH_SIZE)
            .with_n_ubatch(BATCH_SIZE)
            .with_n_threads(threads)
            .with_n_threads_batch(threads);
        let model = ModelContext::try_new_or_recover(model, |model| {
            model.new_context(backend, context_params)
        });
        let model = match model {
            Ok(model) => model,
            Err((model, error)) => {
                drop(projector);
                drop(model);
                return Err(CoreError::WorkerUnavailable(format!(
                    "could not create ASR context: {error}"
                )));
            }
        };
        let native = Self {
            projector,
            model,
            closed,
        };
        ensure_open(&native.closed)?;
        Ok(native)
    }

    pub fn generate(
        &mut self,
        samples: &[f32],
        language: Option<&str>,
        options: &WorkerTranscriptionConfig,
        max_tokens: u32,
    ) -> Result<TranscriptionOutput, CoreError> {
        ensure_open(&self.closed)?;
        let bitmap = MtmdBitmap::from_audio_data(samples).map_err(inference_error)?;
        let prefix = language
            .map(|value| format!("language {value}<asr_text>"))
            .unwrap_or_default();
        let prompt = format!(
            "<|im_start|>system\n<|im_end|>\n<|im_start|>user\n{}<|im_end|>\n<|im_start|>assistant\n{prefix}",
            mtmd_default_marker()
        );
        let chunks = self
            .projector
            .tokenize(
                MtmdInputText {
                    text: prompt,
                    add_special: true,
                    parse_special: true,
                },
                &[&bitmap],
            )
            .map_err(inference_error)?;
        ensure_open(&self.closed)?;
        let positions = chunks.total_positions();
        if positions < 0 || (positions as u64 + u64::from(max_tokens)) > u64::from(CONTEXT_SIZE) {
            return Err(CoreError::WorkerResponse {
                code: "transcriptionFailure".into(),
                message: "ASR audio prompt and generation budget exceed the context size".into(),
                recoverable: true,
            });
        }
        let projector = &mut self.projector;
        let closed = &self.closed;
        self.model.with_dependent_mut(|model, context| {
            context.clear_kv_cache();
            // No prompt cache is shared between speakers, chunks, or retries.
            let result = chunks.eval_chunks(projector, context, 0, 0, BATCH_SIZE as i32, true);
            ensure_open(closed)?;
            let position = result.map_err(inference_error)?;
            let mut samplers = vec![LlamaSampler::penalties(
                model.n_vocab(),
                64,
                options.repetition_penalty.unwrap_or(1.0),
                0.0,
                0.0,
            )];
            if options.temperature == 0.0 {
                samplers.push(LlamaSampler::greedy());
            } else {
                samplers.extend([
                    LlamaSampler::top_k(40),
                    LlamaSampler::top_p(0.95, 1),
                    LlamaSampler::min_p(0.05, 1),
                    LlamaSampler::temp(options.temperature),
                    LlamaSampler::dist(u32::MAX),
                ]);
            }
            let mut sampler = LlamaSampler::chain_simple(samplers);
            let vocab = model.vocab();
            let mut bytes = Vec::new();
            let mut generation_tokens = 0;
            let mut token_limit_reached = true;
            let mut batch = LlamaBatch::new(1, 1);
            for _ in 0..max_tokens {
                ensure_open(closed)?;
                // sample() also accepts the token into the sampler's repetition history.
                let token = sampler.sample(context, -1);
                ensure_open(closed)?;
                generation_tokens += 1;
                if vocab.is_eog(token) {
                    token_limit_reached = false;
                    break;
                }
                bytes.extend(vocab.token_to_piece(token, true, None));
                if generation_tokens == max_tokens {
                    break;
                }
                batch.clear();
                batch
                    .add(token, position + generation_tokens as i32 - 1, &[0], true)
                    .map_err(inference_error)?;
                let result = context.decode(&mut batch);
                ensure_open(closed)?;
                result.map_err(inference_error)?;
            }
            // Tokens can split Japanese UTF-8 characters. Decode the complete byte stream.
            let raw = decode_output(&bytes, token_limit_reached)?;
            let (text, language) = parse_output(raw, language);
            Ok(TranscriptionOutput {
                text,
                language,
                generation_tokens,
                prompt_tokens: chunks.total_tokens() as u32,
                token_limit_reached,
            })
        })
    }
}

pub(super) fn ensure_open(closed: &AtomicBool) -> Result<(), CoreError> {
    if closed.load(Ordering::Acquire) {
        Err(CoreError::WorkerClosed)
    } else {
        Ok(())
    }
}

fn inference_error(error: impl std::fmt::Display) -> CoreError {
    CoreError::WorkerResponse {
        code: "transcriptionFailure".into(),
        message: format!("llama.cpp audio inference failed: {error}"),
        recoverable: false,
    }
}

fn decode_output(bytes: &[u8], token_limit_reached: bool) -> Result<&str, CoreError> {
    match std::str::from_utf8(bytes) {
        Ok(text) => Ok(text),
        // A generation limit can cut a character between byte-level tokens.
        // Preserve its complete prefix, but do not hide malformed interior bytes.
        Err(error) if token_limit_reached && error.error_len().is_none() => {
            Ok(std::str::from_utf8(&bytes[..error.valid_up_to()]).expect("validated UTF-8 prefix"))
        }
        Err(error) => Err(inference_error(error)),
    }
}

fn parse_output(raw: &str, forced_language: Option<&str>) -> (String, String) {
    let raw = raw.replace("<|im_end|>", "");
    if let Some(language) = forced_language {
        return (
            raw.split_once("<asr_text>")
                .map_or(raw.as_str(), |(_, text)| text)
                .to_owned(),
            language.to_owned(),
        );
    }
    if let Some((header, text)) = raw.split_once("<asr_text>") {
        let language = header
            .trim()
            .strip_prefix("language")
            .filter(|value| value.starts_with(char::is_whitespace))
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != "None")
            .unwrap_or("Unknown");
        (text.to_owned(), language.to_owned())
    } else {
        (raw, "Unknown".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_engine_does_not_start_loading() {
        let files = ModelFiles {
            model: "missing.gguf".into(),
            projector: "missing-mmproj.gguf".into(),
        };
        assert!(matches!(
            NativeModel::load(&files, Arc::new(AtomicBool::new(true))),
            Err(CoreError::WorkerClosed)
        ));
    }

    #[test]
    fn byte_level_tokens_preserve_japanese_and_only_trim_a_limited_partial_suffix() {
        let bytes = "こんにちは".as_bytes();
        assert_eq!(decode_output(bytes, false).unwrap(), "こんにちは");
        assert_eq!(
            decode_output(&bytes[..bytes.len() - 1], true).unwrap(),
            "こんにち"
        );
        assert!(decode_output(&bytes[..bytes.len() - 1], false).is_err());
        assert!(decode_output(&[b'a', 0xff, b'b'], true).is_err());
    }

    #[test]
    fn language_tag_absence_keeps_the_transcript() {
        for (raw, text, language) in [
            (
                "language Japanese<asr_text>こんにちは",
                "こんにちは",
                "Japanese",
            ),
            (
                "language\tJapanese<asr_text>こんにちは",
                "こんにちは",
                "Japanese",
            ),
            ("language None<asr_text>こんにちは", "こんにちは", "Unknown"),
            ("こんにちは", "こんにちは", "Unknown"),
            ("", "", "Unknown"),
        ] {
            assert_eq!(parse_output(raw, None), (text.into(), language.into()));
        }
        assert_eq!(
            parse_output("こんにちは", Some("Japanese")),
            ("こんにちは".into(), "Japanese".into())
        );
    }
}
