use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig, Wave};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const MODEL_FILE_NAMES: [&str; 4] = [
    "encoder.int8.onnx",
    "decoder.int8.onnx",
    "joiner.int8.onnx",
    "tokens.txt",
];

static RECOGNIZER: OnceLock<Result<Mutex<OfflineRecognizer>, String>> = OnceLock::new();

/// Transcribes a mono 16 kHz WAV with the bundled native sherpa-onnx runtime
/// and the English-only Parakeet TDT v2 model. Model files are kept outside
/// the executable so deployments can distribute the large weights separately.
pub fn transcribe_audio(audio_path: &Path) -> Result<String, String> {
    let audio_path = audio_path
        .to_str()
        .ok_or_else(|| "Audio path is not valid UTF-8".to_string())?;
    let wave = Wave::read(audio_path)
        .ok_or_else(|| format!("Could not read captured WAV: {audio_path}"))?;
    if wave.sample_rate() != 16_000 {
        return Err(format!(
            "Captured WAV must be 16 kHz mono; found {} Hz",
            wave.sample_rate()
        ));
    }
    if wave.num_samples() <= 0 {
        return Err("Captured WAV contains no audio samples".into());
    }

    let recognizer = RECOGNIZER.get_or_init(initialize_recognizer);
    let recognizer = match recognizer {
        Ok(recognizer) => recognizer,
        Err(error) => return Err(error.clone()),
    };
    let recognizer = recognizer
        .lock()
        .map_err(|_| "Offline speech recognizer lock was poisoned".to_string())?;
    let stream = recognizer.create_stream();
    stream.accept_waveform(wave.sample_rate(), wave.samples());
    recognizer.decode(&stream);
    stream
        .get_result()
        .map(|result| result.text.trim().to_string())
        .ok_or_else(|| "Offline speech recognizer returned no result".into())
}

fn initialize_recognizer() -> Result<Mutex<OfflineRecognizer>, String> {
    let model_dir = resolve_model_dir()?;
    let mut config = OfflineRecognizerConfig::default();
    config.model_config.transducer = OfflineTransducerModelConfig {
        encoder: Some(
            model_dir
                .join(MODEL_FILE_NAMES[0])
                .to_string_lossy()
                .into_owned(),
        ),
        decoder: Some(
            model_dir
                .join(MODEL_FILE_NAMES[1])
                .to_string_lossy()
                .into_owned(),
        ),
        joiner: Some(
            model_dir
                .join(MODEL_FILE_NAMES[2])
                .to_string_lossy()
                .into_owned(),
        ),
    };
    config.model_config.tokens = Some(
        model_dir
            .join(MODEL_FILE_NAMES[3])
            .to_string_lossy()
            .into_owned(),
    );
    config.model_config.model_type = Some("nemo_transducer".into());
    config.model_config.provider = Some("cpu".into());
    config.model_config.num_threads = 6;
    config.decoding_method = Some("greedy_search".into());

    OfflineRecognizer::create(&config)
        .map(Mutex::new)
        .ok_or_else(|| {
            format!(
                "Could not initialize Parakeet model in {}",
                model_dir.display()
            )
        })
}

fn resolve_model_dir() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("VOICEOPERATOR_ASR_MODEL_DIR") {
        let path = PathBuf::from(path);
        return validate_model_dir(path);
    }

    let mut candidates = Vec::new();
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        candidates.push(exe_dir.join("models").join("parakeet-v2-en"));
    }
    if let Ok(current_dir) = std::env::current_dir() {
        candidates.push(current_dir.join("models").join("parakeet-v2-en"));
        if let Some(parent_dir) = current_dir.parent() {
            candidates.push(parent_dir.join("models").join("parakeet-v2-en"));
        }
    }

    candidates
        .into_iter()
        .find(|path| is_model_dir(path))
        .ok_or_else(|| {
            "English ASR model not found. Set VOICEOPERATOR_ASR_MODEL_DIR to the Parakeet v2 model directory, or place it in models\\parakeet-v2-en beside the executable.".into()
        })
}

fn validate_model_dir(path: PathBuf) -> Result<PathBuf, String> {
    if is_model_dir(&path) {
        Ok(path)
    } else {
        Err(format!(
            "Parakeet model directory is incomplete: {}",
            path.display()
        ))
    }
}

fn is_model_dir(path: &Path) -> bool {
    MODEL_FILE_NAMES
        .iter()
        .all(|name| path.join(name).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_directory_requires_all_runtime_files() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("models");
        assert!(!is_model_dir(&path));
    }
}
