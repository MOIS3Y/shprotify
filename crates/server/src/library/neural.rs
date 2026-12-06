//! Offline inference over verified catalog audio using local ONNX weights.

mod mel;

use std::{
    collections::BTreeMap,
    env, fs,
    io::Seek,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, anyhow, ensure};
use ort::{
    environment::Environment,
    session::Session,
    value::{Tensor, TensorElementType},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::task::spawn_blocking;
use utoipa::ToSchema;

use crate::config::NeuralAnalysisConfig;

use self::mel::{BANDS, FRAMES, Mel, RATE, SEGMENT_SECONDS, segment_starts};
use super::audio_analysis::{decode_pcm, open_indexed_source, pcm_samples};

const DIMENSIONS: usize = 1280;
const EMBEDDING_REVISION: &str = "discogs-effnet-mel-v1";
const MOOD_REVISION: &str = "jamendo-patch-mean-v2";
const MOOD_CLASSES: usize = 56;

/// A supported library mix, in its display order.
#[derive(
    Clone,
    Copy,
    Debug,
    Deserialize,
    Eq,
    Ord,
    PartialEq,
    PartialOrd,
    Serialize,
    ToSchema,
)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mood {
    Calm,
    Energetic,
    Melancholic,
    #[serde(rename = "good_mood")]
    Cheerful,
    OnTheRoad,
    Focus,
    NightMix,
    Workout,
    Dark,
    Party,
    Cinematic,
    Romantic,
}

impl Mood {
    /// Mixes available in this API version.
    pub(crate) const ALL: [Self; 12] = [
        Self::Calm,
        Self::Energetic,
        Self::Melancholic,
        Self::Cheerful,
        Self::OnTheRoad,
        Self::Focus,
        Self::NightMix,
        Self::Workout,
        Self::Dark,
        Self::Party,
        Self::Cinematic,
        Self::Romantic,
    ];

    /// Baseline mean score required for this mix.
    pub(crate) fn minimum_score(self) -> f32 {
        match self {
            Self::Calm => 0.035,
            Self::Energetic => 0.20,
            Self::Melancholic => 0.045,
            Self::Cheerful => 0.085,
            Self::OnTheRoad => 0.020,
            Self::Focus => 0.055,
            Self::NightMix => 0.070,
            Self::Workout => 0.048,
            Self::Dark => 0.068,
            Self::Party => 0.039,
            Self::Cinematic => 0.041,
            Self::Romantic => 0.044,
        }
    }

    /// Stable API, configuration and snapshot identifier.
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Calm => "calm",
            Self::Energetic => "energetic",
            Self::Melancholic => "melancholic",
            Self::Cheerful => "good_mood",
            Self::OnTheRoad => "on_the_road",
            Self::Focus => "focus",
            Self::NightMix => "night_mix",
            Self::Workout => "workout",
            Self::Dark => "dark",
            Self::Party => "party",
            Self::Cinematic => "cinematic",
            Self::Romantic => "romantic",
        }
    }

    /// Model labels and weights used to score candidates for this mix.
    pub(crate) fn terms(self) -> &'static [(&'static str, f32)] {
        match self {
            Self::Calm => &[("calm", 1.0)],
            Self::Energetic => &[("energetic", 1.0)],
            Self::Melancholic => &[("melancholic", 1.0)],
            Self::Cheerful => &[("happy", 1.0)],
            Self::OnTheRoad => {
                &[("travel", 0.7), ("adventure", 0.2), ("upbeat", 0.1)]
            }
            Self::Focus => {
                &[("background", 0.6), ("meditative", 0.25), ("soft", 0.15)]
            }
            Self::NightMix => &[("relaxing", 1.0)],
            Self::Workout => &[("sport", 1.0)],
            Self::Dark => &[("dark", 1.0)],
            Self::Party => &[("party", 1.0)],
            Self::Cinematic => &[("film", 0.5), ("movie", 0.5)],
            Self::Romantic => &[("romantic", 1.0)],
        }
    }
}

// Output ordering from the official MTG-Jamendo ONNX model metadata.
const MOOD_LABELS: [&str; MOOD_CLASSES] = [
    "action",
    "adventure",
    "advertising",
    "background",
    "ballad",
    "calm",
    "children",
    "christmas",
    "commercial",
    "cool",
    "corporate",
    "dark",
    "deep",
    "documentary",
    "drama",
    "dramatic",
    "dream",
    "emotional",
    "energetic",
    "epic",
    "fast",
    "film",
    "fun",
    "funny",
    "game",
    "groovy",
    "happy",
    "heavy",
    "holiday",
    "hopeful",
    "inspiring",
    "love",
    "meditative",
    "melancholic",
    "melodic",
    "motivational",
    "movie",
    "nature",
    "party",
    "positive",
    "powerful",
    "relaxing",
    "retro",
    "romantic",
    "sad",
    "sexy",
    "slow",
    "soft",
    "soundscape",
    "space",
    "sport",
    "summer",
    "trailer",
    "travel",
    "upbeat",
    "uplifting",
];

/// Mean scores keyed by the model's original labels.
pub(crate) type MoodScores = BTreeMap<&'static str, f32>;

/// Cache identity includes weight hashes and preprocessing revisions.
#[derive(Debug)]
pub(crate) struct ModelKeys {
    pub(crate) embedding: String,
    pub(crate) mood: Option<String>,
}

/// Persist one normalized embedding and optional mean mood scores.
pub(crate) struct Features {
    pub(crate) embedding: Vec<u8>,
    pub(crate) moods: Option<MoodScores>,
}

/// The configured sessions are reused by the single background worker.
pub(crate) struct Analyzer {
    pub(crate) keys: ModelKeys,
    sessions: Arc<Mutex<Sessions>>,
}

struct Sessions {
    mel: Mel,
    embedding: Session,
    embedding_output: String,
    mood: Option<Session>,
}

impl Analyzer {
    /// Load and validate the supported model pair at server start.
    pub(crate) fn load(config: &NeuralAnalysisConfig) -> Result<Option<Self>> {
        if !config.enabled {
            return Ok(None);
        }
        let embedding_path = config
            .embedding_model_path
            .as_deref()
            .context("Missing neural embedding model path")?;
        let runtime = env::var_os("ORT_DYLIB_PATH")
            .filter(|path| !path.is_empty())
            .map_or_else(
                || {
                    PathBuf::from(format!(
                        "{}onnxruntime{}",
                        env::consts::DLL_PREFIX,
                        env::consts::DLL_SUFFIX
                    ))
                },
                PathBuf::from,
            );
        let environment = ort::init_from(&runtime)
            .with_context(|| {
                format!(
                    "Cannot load ONNX Runtime from {}; set ORT_DYLIB_PATH \
                 or start in the Nix dev shell",
                    runtime.display(),
                )
            })?
            .build()
            .context("Cannot initialize ONNX Runtime")?;
        let (embedding, embedding_key) = load_model(
            &environment,
            embedding_path,
            config.threads,
            EMBEDDING_REVISION,
        )?;
        let embedding_output = output_name(&embedding, DIMENSIONS)?;
        check_input(&embedding, &[FRAMES as i64, BANDS as i64])?;

        let (mood, mood_key) = if let Some(path) = &config.mood_model_path {
            let (session, key) =
                load_model(&environment, path, config.threads, MOOD_REVISION)?;
            check_input(&session, &[DIMENSIONS as i64])?;
            ensure!(
                session.outputs().len() == 1,
                "Expected one Jamendo classifier output"
            );
            output_name(&session, MOOD_CLASSES)?;
            (Some(session), Some(key))
        } else {
            (None, None)
        };
        Ok(Some(Self {
            keys: ModelKeys {
                embedding: embedding_key,
                mood: mood_key,
            },
            sessions: Arc::new(Mutex::new(Sessions {
                mel: Mel::new(),
                embedding,
                embedding_output,
                mood,
            })),
        }))
    }

    /// Decode bounded clips from an indexed descriptor, then run CPU inference.
    pub(crate) async fn analyze(
        &self,
        roots: Arc<Vec<PathBuf>>,
        path: PathBuf,
        expected_state: String,
        sha256: String,
        duration_ms: Option<i64>,
    ) -> Result<Features> {
        let (path, mut file, state) = spawn_blocking(move || {
            let (file, state) =
                open_indexed_source(&roots, &path, &expected_state, &sha256)?;
            Ok::<_, anyhow::Error>((path, file, state))
        })
        .await??;

        let mut clips = Vec::new();
        let duration = duration_ms.unwrap_or_default() as f64 / 1000.0;
        for start in segment_starts(duration) {
            // FFmpeg inherits the open file description, including its cursor.
            file.rewind()?;
            clips.push(
                decode_pcm(&file, RATE as u32, start, SEGMENT_SECONDS as u32)
                    .await?,
            );
        }
        let sessions = Arc::clone(&self.sessions);
        spawn_blocking(move || {
            state.verify(&file, &path)?;
            sessions
                .lock()
                .map_err(|_| anyhow!("Neural analysis worker is unavailable"))?
                .infer(clips)
        })
        .await?
    }
}

impl Sessions {
    fn infer(&mut self, clips: Vec<Vec<u8>>) -> Result<Features> {
        let mut input = Vec::new();
        for clip in clips {
            self.mel.append_clip(pcm_samples(&clip)?, &mut input)?;
        }
        let patches = input.len() / (FRAMES * BANDS);
        let input = Tensor::from_array(([patches, FRAMES, BANDS], input))?;
        let outputs = self.embedding.run(ort::inputs![input])?;
        let (shape, values) = outputs
            .get(&self.embedding_output)
            .context("Missing Discogs-EffNet embedding")?
            .try_extract_tensor::<f32>()?;
        ensure!(
            shape[..] == [patches as i64, DIMENSIONS as i64]
                && values.iter().all(|value| value.is_finite()),
            "Unexpected Discogs-EffNet output"
        );
        let embedding = unit_mean(values)?;
        let moods = self
            .mood
            .as_mut()
            .map(|session| classify(session, patches, values))
            .transpose()?;
        Ok(Features {
            embedding: embedding
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect(),
            moods,
        })
    }
}

fn load_model(
    environment: &Environment,
    path: &Path,
    threads: usize,
    revision: &str,
) -> Result<(Session, String)> {
    let source = fs::read(path)
        .with_context(|| format!("Cannot read model {}", path.display()))?;
    // Hash the same bytes from which the session will load.
    let hash: String = Sha256::digest(&source)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let key = format!("{revision}:{hash}");
    let session = Session::builder(environment)?
        .with_intra_threads(threads)
        .map_err(|error| anyhow!("{error}"))?
        .with_inter_threads(1)
        .map_err(|error| anyhow!("{error}"))?
        .with_intra_op_spinning(false)
        .map_err(|error| anyhow!("{error}"))?
        .commit_from_memory(&source)
        .with_context(|| format!("Cannot open model {}", path.display()))?;
    Ok((session, key))
}

/// The supported models accept only float tensors with a dynamic batch axis.
fn check_input(session: &Session, dimensions: &[i64]) -> Result<()> {
    ensure!(
        matches!(session.inputs(), [input] if
            input.dtype().tensor_type() == Some(TensorElementType::Float32)
            && input.dtype().tensor_shape().is_some_and(|shape|
                shape.first() == Some(&-1) && shape[1..] == *dimensions)),
        "Incompatible ONNX model input for shape {dimensions:?}"
    );
    Ok(())
}

fn output_name(session: &Session, dimension: usize) -> Result<String> {
    session
        .outputs()
        .iter()
        .find(|output| {
            output.dtype().tensor_type() == Some(TensorElementType::Float32)
                && output.dtype().tensor_shape().is_some_and(|shape| {
                    shape.len() == 2 && shape[1] == dimension as i64
                })
        })
        .map(|output| output.name().to_owned())
        .with_context(|| format!("Model lacks a {dimension}-value output"))
}

fn classify(
    session: &mut Session,
    patches: usize,
    values: &[f32],
) -> Result<MoodScores> {
    let input = Tensor::from_array(([patches, DIMENSIONS], values.to_vec()))?;
    let outputs = session.run(ort::inputs![input])?;
    let (shape, scores) = outputs[0].try_extract_tensor::<f32>()?;
    ensure!(
        shape[..] == [patches as i64, MOOD_CLASSES as i64]
            && scores.iter().all(|&score| (0.0..=1.0).contains(&score)),
        "Unexpected MTG-Jamendo scores"
    );
    let mut totals = [0.0; MOOD_CLASSES];
    for patch in scores.as_chunks::<MOOD_CLASSES>().0 {
        for (total, score) in totals.iter_mut().zip(patch) {
            *total += score;
        }
    }
    Ok(MOOD_LABELS
        .into_iter()
        .zip(totals.map(|total| total / patches as f32))
        .collect())
}

/// Unit length makes later dot products equivalent to cosine similarity.
fn unit_mean(values: &[f32]) -> Result<Vec<f32>> {
    let mut vector = vec![0.0; DIMENSIONS];
    for patch in values.as_chunks::<DIMENSIONS>().0 {
        for (sum, &value) in vector.iter_mut().zip(patch) {
            *sum += value;
        }
    }
    let norm = dot(&vector, &vector).sqrt();
    ensure!(norm.is_finite() && norm > 0.0, "Invalid embedding norm");
    for value in &mut vector {
        *value /= norm;
    }
    Ok(vector)
}

/// Read the little-endian embedding without depending on BLOB alignment.
pub(crate) fn vector(bytes: &[u8]) -> Option<Vec<f32>> {
    if bytes.len() != DIMENSIONS * size_of::<f32>() {
        return None;
    }
    let values: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
        .collect();
    values
        .iter()
        .all(|value| value.is_finite())
        .then_some(values)
}

/// Cosine similarity for normalized embeddings from the same model.
pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}
