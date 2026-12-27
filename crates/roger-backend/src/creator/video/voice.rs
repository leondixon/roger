use crate::creator::video::renderer::{find_executable, run_command_with_cancel};
use crate::creator::video::storyboard::{
    normalize_spoken_text, sanitize_id_token, split_for_tts_chunks, Storyboard, MAX_TTS_CHUNK_CHARS,
};
use crate::creator::video::RenderOptions;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::process::Command;

const PAD_BEFORE_SEC: f64 = 0.25;
const INTER_CHUNK_PAUSE_SEC: f64 = 0.06;
const INTER_BEAT_PAUSE_SEC: f64 = 0.22;
const PAD_AFTER_SEC: f64 = 0.55;
const MIN_SINGLE_CHUNK_SCENE_SEC: f64 = 2.8;
const SILENT_WPM: f64 = 155.0;
const TTS_TIMEOUT_SECS: u64 = 120;
const SAY_RATE_WPM: &str = "188";
const SILENCE_TRIM_FILTER: &str = "silenceremove=start_periods=1:start_threshold=-45dB:start_silence=0.02:stop_periods=-1:stop_threshold=-45dB:stop_silence=0.04";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TimedWord {
    pub word: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CaptionSegment {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SegmentTiming {
    pub id: String,
    pub text: String,
    pub start: f64,
    pub end: f64,
    #[serde(default)]
    pub reveals: Vec<String>,
    #[serde(default)]
    pub active: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SceneTiming {
    pub id: String,
    pub start: f64,
    pub end: f64,
    pub words: Vec<TimedWord>,
    pub cues: BTreeMap<String, f64>,
    pub captions: Vec<CaptionSegment>,
    #[serde(default)]
    pub segments: Vec<SegmentTiming>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VoiceTrack {
    pub audio_path: Option<PathBuf>,
    pub duration_sec: f64,
    pub voice_source: String,
    #[serde(default)]
    pub voice_fallback_reason: Option<String>,
    pub scenes: Vec<SceneTiming>,
}

#[derive(Debug, Deserialize)]
struct FilmTimingJson {
    duration: f64,
    #[serde(default)]
    scenes: Vec<FilmSceneTimingJson>,
}

#[derive(Debug, Deserialize)]
struct FilmSceneTimingJson {
    id: String,
    start: f64,
    end: f64,
    #[serde(default)]
    speech_start: Option<f64>,
    #[serde(default)]
    speech_end: Option<f64>,
    #[cfg(test)]
    #[serde(default)]
    words: Vec<TimedWord>,
    #[cfg(test)]
    #[serde(default)]
    cues: BTreeMap<String, f64>,
}

#[derive(Debug, Clone)]
struct PlannedChunk {
    section_id: String,
    spoken_text: String,
}

#[derive(Debug, Clone)]
struct PlannedSegment {
    id: String,
    text: String,
    reveals: Vec<String>,
    active: Option<String>,
    chunks: Vec<PlannedChunk>,
}

#[derive(Debug, Clone)]
struct PlannedSceneBeats {
    id: String,
    segments: Vec<PlannedSegment>,
}

fn sanitize_for_film_script(text: &str) -> String {
    normalize_spoken_text(text)
        .replace(['{', '}', '\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_beat_film_script(storyboard: &Storyboard) -> (String, Vec<PlannedSceneBeats>) {
    let mut out = String::new();
    let mut planned_scenes = Vec::with_capacity(storyboard.scenes.len());

    for (scene_idx, scene) in storyboard.scenes.iter().enumerate() {
        let safe_scene_id = sanitize_id_token(&scene.id, &format!("scene_{}", scene_idx + 1));
        let mut planned_segments = Vec::new();
        let mut total_chunks = 0usize;

        for (seg_idx, seg) in scene.normalized_segments().into_iter().enumerate() {
            let spoken = sanitize_for_film_script(&seg.text);
            let chunk_texts = split_for_tts_chunks(&spoken, MAX_TTS_CHUNK_CHARS);
            if chunk_texts.is_empty() {
                continue;
            }
            let chunks: Vec<PlannedChunk> = chunk_texts
                .into_iter()
                .enumerate()
                .map(|(chunk_idx, spoken_text)| PlannedChunk {
                    section_id: format!("s{scene_idx}_{safe_scene_id}__{seg_idx}__{chunk_idx}"),
                    spoken_text,
                })
                .collect();
            total_chunks += chunks.len();
            planned_segments.push(PlannedSegment {
                id: seg.id,
                text: seg.text,
                reveals: seg.reveals,
                active: seg.active,
                chunks,
            });
        }

        let is_single_chunk_scene = total_chunks == 1;
        let mut emitted = 0usize;
        for (seg_pos, seg) in planned_segments.iter().enumerate() {
            let is_last_seg = seg_pos + 1 == planned_segments.len();
            for (chunk_pos, chunk) in seg.chunks.iter().enumerate() {
                let is_first_in_scene = emitted == 0;
                let is_last_in_seg = chunk_pos + 1 == seg.chunks.len();
                let is_last_in_scene = is_last_seg && is_last_in_seg;

                let pad_before = if is_first_in_scene {
                    PAD_BEFORE_SEC
                } else {
                    0.0
                };
                let pad_after = if is_last_in_scene {
                    PAD_AFTER_SEC
                } else if is_last_in_seg {
                    INTER_BEAT_PAUSE_SEC
                } else {
                    INTER_CHUNK_PAUSE_SEC
                };
                let min_duration = if is_single_chunk_scene && is_last_in_scene {
                    MIN_SINGLE_CHUNK_SCENE_SEC
                } else {
                    0.0
                };

                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&format!(
                    "## {}\npad_before: {}\npad_after: {}\nmin_duration: {}\n\n{}\n",
                    chunk.section_id, pad_before, pad_after, min_duration, chunk.spoken_text
                ));
                emitted += 1;
            }
        }

        planned_scenes.push(PlannedSceneBeats {
            id: scene.id.clone(),
            segments: planned_segments,
        });
    }

    (out, planned_scenes)
}

#[cfg(test)]
pub fn build_film_script(storyboard: &Storyboard) -> String {
    build_beat_film_script(storyboard).0
}

#[cfg(test)]
pub fn parse_film_timing_json(json_str: &str, audio_path: PathBuf) -> Result<VoiceTrack, String> {
    let parsed: FilmTimingJson = serde_json::from_str(json_str)
        .map_err(|e| format!("Failed to parse film timing.json: {e}"))?;

    let mut scenes = Vec::with_capacity(parsed.scenes.len());
    for sc in parsed.scenes {
        let captions = build_captions(&sc.words);
        scenes.push(SceneTiming {
            id: sc.id,
            start: sc.start,
            end: sc.end,
            words: sc.words,
            cues: sc.cues,
            captions,
            segments: Vec::new(),
        });
    }

    let duration_sec = parsed
        .duration
        .max(scenes.last().map(|s| s.end).unwrap_or(0.0));

    Ok(VoiceTrack {
        audio_path: Some(audio_path),
        duration_sec,
        voice_source: "kokoro".to_string(),
        voice_fallback_reason: None,
        scenes,
    })
}

fn partition_words_for_chunks(orig_words: &[String], chunk_weights: &[usize]) -> Vec<Vec<String>> {
    if chunk_weights.len() <= 1 || orig_words.is_empty() {
        return vec![orig_words.to_vec(); chunk_weights.len().max(1)];
    }
    let total_weight: usize = chunk_weights.iter().map(|w| (*w).max(1)).sum();
    let total_words = orig_words.len();
    let mut out = Vec::with_capacity(chunk_weights.len());
    let mut cursor = 0usize;
    let mut acc_weight = 0usize;

    for (idx, &w) in chunk_weights.iter().enumerate() {
        acc_weight += w.max(1);
        let remaining_chunks = chunk_weights.len() - idx - 1;
        let end = if remaining_chunks == 0 {
            total_words
        } else {
            let target = (total_words * acc_weight + total_weight / 2) / total_weight;
            let max_end = total_words.saturating_sub(remaining_chunks);
            let min_end = (cursor + 1).min(total_words);
            target.max(min_end).min(max_end).max(cursor)
        };
        out.push(orig_words[cursor..end].to_vec());
        cursor = end;
    }

    out
}

fn assemble_beat_voice_track(
    json_str: &str,
    planned_scenes: &[PlannedSceneBeats],
    audio_path: PathBuf,
) -> Result<VoiceTrack, String> {
    let parsed: FilmTimingJson = serde_json::from_str(json_str)
        .map_err(|e| format!("Failed to parse film timing.json: {e}"))?;

    let by_id: HashMap<&str, &FilmSceneTimingJson> = parsed
        .scenes
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();

    let mut scenes = Vec::with_capacity(planned_scenes.len());
    let mut last_scene_end = 0.0f64;

    for planned_scene in planned_scenes {
        let mut scene_start: Option<f64> = None;
        let mut scene_end = last_scene_end;
        let mut scene_words = Vec::new();
        let mut scene_captions = Vec::new();
        let mut scene_cues = BTreeMap::new();
        let mut scene_segments = Vec::with_capacity(planned_scene.segments.len());

        for seg in &planned_scene.segments {
            let mut chunk_timings = Vec::with_capacity(seg.chunks.len());
            for chunk in &seg.chunks {
                let timing = by_id
                    .get(chunk.section_id.as_str())
                    .copied()
                    .ok_or_else(|| format!("Missing timing section {}", chunk.section_id))?;
                if scene_start.is_none() {
                    scene_start = Some(timing.start);
                }
                scene_end = scene_end.max(timing.end);
                chunk_timings.push((chunk, timing));
            }

            let Some((_, first_timing)) = chunk_timings.first() else {
                continue;
            };
            let Some((_, last_timing)) = chunk_timings.last() else {
                continue;
            };

            let seg_start = first_timing.speech_start.unwrap_or(first_timing.start);
            let seg_end = last_timing
                .speech_end
                .unwrap_or(last_timing.end)
                .max(seg_start + 0.05);

            let orig_words: Vec<String> = seg.text.split_whitespace().map(str::to_string).collect();
            let seg_words = if chunk_timings.len() == 1 {
                distribute_words(&orig_words, seg_start, seg_end)
            } else {
                let weights: Vec<usize> = chunk_timings
                    .iter()
                    .map(|(chunk, _)| chunk.spoken_text.split_whitespace().count().max(1))
                    .collect();
                let partitioned = partition_words_for_chunks(&orig_words, &weights);
                let mut words_acc = Vec::with_capacity(orig_words.len());
                for ((_, timing), word_slice) in chunk_timings.iter().zip(partitioned.iter()) {
                    let c_start = timing.speech_start.unwrap_or(timing.start);
                    let c_end = timing.speech_end.unwrap_or(timing.end).max(c_start + 0.05);
                    words_acc.extend(distribute_words(word_slice, c_start, c_end));
                }
                words_acc
            };

            let seg_captions = build_captions(&seg_words);
            scene_words.extend(seg_words);
            scene_captions.extend(seg_captions);

            for target in &seg.reveals {
                scene_cues.entry(target.clone()).or_insert(seg_start);
            }
            if let Some(active) = &seg.active {
                scene_cues.entry(active.clone()).or_insert(seg_start);
            }

            scene_segments.push(SegmentTiming {
                id: seg.id.clone(),
                text: seg.text.clone(),
                start: seg_start,
                end: seg_end,
                reveals: seg.reveals.clone(),
                active: seg.active.clone(),
            });
        }

        let start = scene_start.unwrap_or(last_scene_end);
        let end = scene_end.max(start);
        last_scene_end = end;

        scenes.push(SceneTiming {
            id: planned_scene.id.clone(),
            start,
            end,
            words: scene_words,
            cues: scene_cues,
            captions: scene_captions,
            segments: scene_segments,
        });
    }

    let duration_sec = parsed
        .duration
        .max(scenes.last().map(|s| s.end).unwrap_or(0.0));

    Ok(VoiceTrack {
        audio_path: Some(audio_path),
        duration_sec,
        voice_source: "kokoro".to_string(),
        voice_fallback_reason: None,
        scenes,
    })
}

fn word_weight(word: &str) -> f64 {
    let chars = word.chars().filter(|c| c.is_alphanumeric()).count().max(2) as f64;
    let pause = if word.ends_with('.') || word.ends_with('?') || word.ends_with('!') {
        3.0
    } else if word.ends_with(',') || word.ends_with(';') || word.ends_with(':') {
        1.5
    } else {
        0.0
    };
    chars + pause
}

fn distribute_words(words: &[String], speech_start: f64, speech_end: f64) -> Vec<TimedWord> {
    if words.is_empty() {
        return Vec::new();
    }
    let span = (speech_end - speech_start).max(0.2);
    let weights: Vec<f64> = words.iter().map(|w| word_weight(w)).collect();
    let total_weight: f64 = weights.iter().sum::<f64>().max(1.0);
    let mut cursor = speech_start;
    let mut out = Vec::with_capacity(words.len());
    for (word, w) in words.iter().zip(weights.iter()) {
        let dur = span * (*w / total_weight);
        let end = (cursor + dur).min(speech_end).max(cursor + 0.02);
        out.push(TimedWord {
            word: word.clone(),
            start: cursor,
            end,
        });
        cursor = end;
    }
    if let Some(last) = out.last_mut() {
        last.end = speech_end.max(last.start + 0.02);
    }
    out
}

pub fn build_captions(words: &[TimedWord]) -> Vec<CaptionSegment> {
    if words.is_empty() {
        return Vec::new();
    }
    let max_words = 10usize;
    let max_chars = 64usize;
    let mut segments = Vec::new();
    let mut i = 0usize;

    while i < words.len() {
        let remaining = words.len() - i;
        let mut end = (i + max_words).min(words.len());

        if remaining > max_words && remaining <= max_words + 3 {
            end = i + remaining.div_ceil(2);
        }

        let mut char_len = 0usize;
        let mut chosen = end;
        for (offset, item) in words[i..end].iter().enumerate() {
            let j = i + offset;
            if offset > 0 {
                char_len += 1;
            }
            let w = &item.word;
            char_len += w.len();
            let count = offset + 1;
            let hard_punct = w.ends_with('.') || w.ends_with('?') || w.ends_with('!');
            let soft_punct = w.ends_with(',') || w.ends_with(';') || w.ends_with(':');
            if count >= 4 && hard_punct {
                chosen = j + 1;
                break;
            }
            if count >= 6 && soft_punct {
                chosen = j + 1;
                break;
            }
            if count >= 6 && char_len > max_chars {
                chosen = j;
                break;
            }
        }

        if chosen <= i {
            chosen = (i + 1).min(words.len());
        }

        let slice = &words[i..chosen];
        let text = slice
            .iter()
            .map(|w| w.word.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let start = slice.first().map(|w| w.start).unwrap_or(0.0);
        let seg_end = slice
            .last()
            .map(|w| w.end)
            .unwrap_or(start + 0.5)
            .max(start + 0.2);

        segments.push(CaptionSegment {
            text,
            start,
            end: seg_end,
        });
        i = chosen;
    }

    segments
}

pub fn build_silent_voice_track(storyboard: &Storyboard) -> VoiceTrack {
    let mut cursor = 0.0f64;
    let mut scenes = Vec::with_capacity(storyboard.scenes.len());

    for scene in &storyboard.scenes {
        let scene_start = cursor;
        let segments = scene.normalized_segments();
        let is_single_beat_scene = segments.len() == 1;
        let mut scene_words = Vec::new();
        let mut scene_captions = Vec::new();
        let mut scene_cues = BTreeMap::new();
        let mut scene_segments = Vec::with_capacity(segments.len());

        for (seg_idx, seg) in segments.iter().enumerate() {
            let orig_words: Vec<String> = seg.text.split_whitespace().map(str::to_string).collect();
            let spoken_sec = (orig_words.len() as f64 / SILENT_WPM * 60.0).max(0.7);
            let pad_before = if seg_idx == 0 { PAD_BEFORE_SEC } else { 0.0 };
            let mut pad_after = if seg_idx + 1 == segments.len() {
                PAD_AFTER_SEC
            } else {
                INTER_BEAT_PAUSE_SEC
            };
            if is_single_beat_scene {
                pad_after = (MIN_SINGLE_CHUNK_SCENE_SEC - pad_before - spoken_sec).max(pad_after);
            }

            let seg_start = cursor + pad_before;
            let seg_end = seg_start + spoken_sec;
            let seg_words = distribute_words(&orig_words, seg_start, seg_end);
            let seg_captions = build_captions(&seg_words);

            scene_words.extend(seg_words);
            scene_captions.extend(seg_captions);

            for target in &seg.reveals {
                scene_cues.entry(target.clone()).or_insert(seg_start);
            }
            if let Some(active) = &seg.active {
                scene_cues.entry(active.clone()).or_insert(seg_start);
            }

            scene_segments.push(SegmentTiming {
                id: seg.id.clone(),
                text: seg.text.clone(),
                start: seg_start,
                end: seg_end,
                reveals: seg.reveals.clone(),
                active: seg.active.clone(),
            });

            cursor += pad_before + spoken_sec + pad_after;
        }

        if cursor - scene_start < MIN_SINGLE_CHUNK_SCENE_SEC {
            cursor = scene_start + MIN_SINGLE_CHUNK_SCENE_SEC;
        }

        scenes.push(SceneTiming {
            id: scene.id.clone(),
            start: scene_start,
            end: cursor,
            words: scene_words,
            cues: scene_cues,
            captions: scene_captions,
            segments: scene_segments,
        });
    }

    VoiceTrack {
        audio_path: None,
        duration_sec: cursor,
        voice_source: "silent".to_string(),
        voice_fallback_reason: None,
        scenes,
    }
}

fn default_film_bin() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let release = home.join("Documents/coding/video-engine/target/release/film");
    if release.is_file() {
        return Some(release);
    }
    let debug = home.join("Documents/coding/video-engine/target/debug/film");
    if debug.is_file() {
        return Some(debug);
    }
    None
}

fn default_kokoro_models_dir() -> Option<PathBuf> {
    Some(dirs::home_dir()?.join(".cache/film/models"))
}

fn kokoro_models_ready(dir: &Path) -> bool {
    dir.join("model.onnx").is_file()
        && dir.join("tokenizer.json").is_file()
        && dir.join("voice.bin").is_file()
}

fn resolve_kokoro_voice_name(options: &RenderOptions) -> Option<String> {
    let candidate = options
        .kokoro_voice
        .clone()
        .or_else(|| std::env::var("ROGER_KOKORO_VOICE").ok())?;
    let trimmed = candidate.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn link_or_copy(src: &Path, dst: &Path) -> std::io::Result<()> {
    if dst.exists() || dst.symlink_metadata().is_ok() {
        let _ = std::fs::remove_file(dst);
    }
    #[cfg(unix)]
    {
        if std::os::unix::fs::symlink(src, dst).is_ok() {
            return Ok(());
        }
    }
    std::fs::copy(src, dst)?;
    Ok(())
}

fn stage_kokoro_models_dir(
    models_dir: &Path,
    options: &RenderOptions,
) -> PathBuf {
    let Some(voice_name) = resolve_kokoro_voice_name(options) else {
        return models_dir.to_path_buf();
    };
    let file_name = if voice_name.ends_with(".bin") {
        voice_name
    } else {
        format!("{voice_name}.bin")
    };
    let voice_path = [
        models_dir.join("voices").join(&file_name),
        models_dir.join(&file_name),
    ]
    .into_iter()
    .find(|p| p.is_file());

    let Some(voice_path) = voice_path else {
        return models_dir.to_path_buf();
    };

    let staged_dir = options.work_dir.join("kokoro_models");
    if std::fs::create_dir_all(&staged_dir).is_err() {
        return models_dir.to_path_buf();
    }

    let ok = link_or_copy(&models_dir.join("model.onnx"), &staged_dir.join("model.onnx")).is_ok()
        && link_or_copy(
            &models_dir.join("tokenizer.json"),
            &staged_dir.join("tokenizer.json"),
        )
        .is_ok()
        && link_or_copy(&voice_path, &staged_dir.join("voice.bin")).is_ok();

    if ok {
        staged_dir
    } else {
        models_dir.to_path_buf()
    }
}

fn summarize_stderr(stderr: &str) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .rev()
        .find(|l| !l.is_empty())
        .unwrap_or("unknown error");
    if line.chars().count() > 220 {
        line.chars().take(220).collect()
    } else {
        line.to_string()
    }
}

async fn try_kokoro_voice(
    storyboard: &Storyboard,
    options: &RenderOptions,
) -> Result<(Option<VoiceTrack>, Option<String>), String> {
    let film_bin = options.film_bin.clone().or_else(default_film_bin);
    let models_dir = options
        .kokoro_models_dir
        .clone()
        .or_else(default_kokoro_models_dir);

    let Some(film_bin) = film_bin else {
        return Ok((None, Some("Kokoro binary not found".to_string())));
    };
    if !film_bin.is_file() {
        return Ok((None, Some("Kokoro binary not found".to_string())));
    }
    let Some(models_dir) = models_dir else {
        return Ok((None, Some("Kokoro models missing".to_string())));
    };
    if !kokoro_models_ready(&models_dir) {
        return Ok((None, Some("Kokoro models missing".to_string())));
    }

    let voice_dir = options.work_dir.join("film_voice");
    tokio::fs::create_dir_all(&voice_dir)
        .await
        .map_err(|e| format!("Failed to create film_voice directory: {e}"))?;

    let script_path = voice_dir.join("script.md");
    let (script_content, planned_scenes) = build_beat_film_script(storyboard);
    tokio::fs::write(&script_path, script_content)
        .await
        .map_err(|e| format!("Failed to write film script.md: {e}"))?;

    let effective_models_dir = stage_kokoro_models_dir(&models_dir, options);

    let mut cmd = Command::new(&film_bin);
    cmd.arg("voice")
        .arg(&voice_dir)
        .arg("--models-dir")
        .arg(&effective_models_dir)
        .arg("--speed")
        .arg("1.03");

    let output = match run_command_with_cancel(
        &mut cmd,
        &options.cancel,
        Duration::from_secs(TTS_TIMEOUT_SECS),
        "film voice",
    )
    .await
    {
        Ok(o) => o,
        Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
        Err(e) => {
            let reason = format!("Kokoro voice error: {e}");
            eprintln!("creator::video {reason}");
            return Ok((None, Some(reason)));
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let reason = format!(
            "Kokoro exited {}: {}",
            output.status,
            summarize_stderr(&stderr)
        );
        eprintln!("creator::video {reason}");
        return Ok((None, Some(reason)));
    }

    let timing_path = voice_dir.join("build/timing.json");
    let wav_path = voice_dir.join("build/voice.wav");
    if !timing_path.is_file() || !wav_path.is_file() {
        let reason = "Kokoro completed without timing.json or voice.wav".to_string();
        eprintln!("creator::video {reason}");
        return Ok((None, Some(reason)));
    }

    let timing_raw = match tokio::fs::read_to_string(&timing_path).await {
        Ok(s) => s,
        Err(e) => {
            let reason = format!("Failed reading Kokoro timing.json: {e}");
            eprintln!("creator::video {reason}");
            return Ok((None, Some(reason)));
        }
    };

    match assemble_beat_voice_track(&timing_raw, &planned_scenes, wav_path) {
        Ok(track) => Ok((Some(track), None)),
        Err(e) => {
            let reason = format!("Failed assembling Kokoro beat timing: {e}");
            eprintln!("creator::video {reason}");
            Ok((None, Some(reason)))
        }
    }
}

pub(crate) fn select_best_macos_voice(list_output: &str) -> Option<String> {
    let preferred = [
        "ava", "zoe", "jamie", "serena", "daniel", "samantha", "karen", "moira", "tessa",
    ];
    let excluded = [
        "bad news",
        "bahh",
        "bells",
        "boing",
        "bubbles",
        "cellos",
        "eddy",
        "flo",
        "fred",
        "good news",
        "grandma",
        "grandpa",
        "jester",
        "junior",
        "organ",
        "ralph",
        "reed",
        "rocko",
        "sandy",
        "shelley",
        "superstar",
        "trinoids",
        "whisper",
        "wobble",
        "zarvox",
    ];

    let mut best: Option<(i32, String)> = None;
    for line in list_output.lines() {
        let before_comment = line.split('#').next().unwrap_or("").trim();
        if before_comment.is_empty() {
            continue;
        }
        let Some((name_part, locale)) = before_comment.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let name = name_part.trim();
        let locale = locale.trim();
        if name.is_empty() || (!locale.starts_with("en_") && !locale.eq_ignore_ascii_case("en")) {
            continue;
        }

        let base_name = name
            .split('(')
            .next()
            .unwrap_or(name)
            .trim()
            .to_ascii_lowercase();
        if excluded.iter().any(|bad| base_name == *bad) {
            continue;
        }

        let tier = if name.contains("(Premium)") {
            300
        } else if name.contains("(Enhanced)") {
            200
        } else {
            100
        };
        let pref_bonus = preferred
            .iter()
            .position(|p| *p == base_name)
            .map(|idx| ((preferred.len() - idx) * 10) as i32)
            .unwrap_or(0);
        let locale_bonus = if locale.eq_ignore_ascii_case("en_US") {
            2
        } else if locale.eq_ignore_ascii_case("en_GB") {
            1
        } else {
            0
        };
        let score = tier + pref_bonus + locale_bonus;

        match &best {
            Some((best_score, _)) if score <= *best_score => {}
            _ => best = Some((score, name.to_string())),
        }
    }

    best.map(|(_, name)| name)
}

async fn probe_best_macos_voice(say_bin: &Path, options: &RenderOptions) -> Option<String> {
    let mut cmd = Command::new(say_bin);
    cmd.args(["-v", "?"]);
    let output = run_command_with_cancel(
        &mut cmd,
        &options.cancel,
        Duration::from_secs(10),
        "say voice list",
    )
    .await
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    select_best_macos_voice(&stdout)
}

async fn probe_duration_sec(
    ffprobe: &Path,
    path: &Path,
    options: &RenderOptions,
) -> Result<f64, String> {
    let mut cmd = Command::new(ffprobe);
    cmd.args([
        "-v",
        "error",
        "-show_entries",
        "format=duration",
        "-of",
        "default=noprint_wrappers=1:nokey=1",
    ])
    .arg(path);

    let output = run_command_with_cancel(
        &mut cmd,
        &options.cancel,
        Duration::from_secs(15),
        "ffprobe",
    )
    .await?;

    if !output.status.success() {
        return Err(format!("ffprobe failed for {}", path.display()));
    }

    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<f64>()
        .map_err(|e| format!("Invalid ffprobe duration output: {e}"))
}

fn concat_escape(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "'\\''")
}

async fn try_macos_say_voice(
    storyboard: &Storyboard,
    options: &RenderOptions,
    fallback_reason: Option<String>,
) -> Result<Option<VoiceTrack>, String> {
    let say_bin = PathBuf::from("/usr/bin/say");
    let (Some(ffmpeg), Some(ffprobe)) = (find_executable("ffmpeg"), find_executable("ffprobe"))
    else {
        return Ok(None);
    };
    if !say_bin.is_file() {
        return Ok(None);
    }

    let chosen_voice = probe_best_macos_voice(&say_bin, options).await;

    let mut cursor = 0.0f64;
    let mut scenes = Vec::with_capacity(storyboard.scenes.len());
    let mut concat_entries = Vec::new();

    for (scene_idx, scene) in storyboard.scenes.iter().enumerate() {
        let scene_start = cursor;
        let normalized: Vec<_> = scene
            .normalized_segments()
            .into_iter()
            .filter_map(|seg| {
                let spoken = sanitize_for_film_script(&seg.text);
                if spoken.is_empty() {
                    None
                } else {
                    Some((seg, spoken))
                }
            })
            .collect();

        if normalized.is_empty() {
            continue;
        }

        let is_single_beat_scene = normalized.len() == 1;
        let mut scene_words = Vec::new();
        let mut scene_captions = Vec::new();
        let mut scene_cues = BTreeMap::new();
        let mut scene_segments = Vec::with_capacity(normalized.len());

        for (seg_idx, (seg, spoken)) in normalized.iter().enumerate() {
            if options.cancel.load(Ordering::Relaxed) {
                return Err("Render cancelled".to_string());
            }

            let text_path = options
                .work_dir
                .join(format!("say_s{scene_idx}_b{seg_idx}.txt"));
            let aiff_path = options
                .work_dir
                .join(format!("say_s{scene_idx}_b{seg_idx}.aiff"));
            let trim_path = options
                .work_dir
                .join(format!("say_s{scene_idx}_b{seg_idx}_trim.wav"));
            let wav_path = options
                .work_dir
                .join(format!("say_s{scene_idx}_b{seg_idx}.wav"));

            tokio::fs::write(&text_path, spoken)
                .await
                .map_err(|e| format!("Failed writing say text file: {e}"))?;

            let mut say_cmd = Command::new(&say_bin);
            if let Some(voice) = &chosen_voice {
                say_cmd.arg("-v").arg(voice);
            }
            say_cmd
                .arg("-r")
                .arg(SAY_RATE_WPM)
                .arg("-f")
                .arg(&text_path)
                .arg("-o")
                .arg(&aiff_path);

            let say_out = match run_command_with_cancel(
                &mut say_cmd,
                &options.cancel,
                Duration::from_secs(TTS_TIMEOUT_SECS),
                "say",
            )
            .await
            {
                Ok(o) => o,
                Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
                Err(e) => {
                    eprintln!("creator::video macOS say failed: {e}");
                    return Ok(None);
                }
            };
            if !say_out.status.success() {
                let stderr = String::from_utf8_lossy(&say_out.stderr);
                eprintln!(
                    "creator::video macOS say exited {}: {}",
                    say_out.status,
                    stderr.trim()
                );
                return Ok(None);
            }

            let raw_dur = match probe_duration_sec(&ffprobe, &aiff_path, options).await {
                Ok(d) => d.max(0.15),
                Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
                Err(e) => {
                    eprintln!("creator::video ffprobe failed: {e}");
                    return Ok(None);
                }
            };

            let mut trim_cmd = Command::new(&ffmpeg);
            trim_cmd
                .args(["-v", "error", "-y", "-i"])
                .arg(&aiff_path)
                .args([
                    "-af",
                    SILENCE_TRIM_FILTER,
                    "-ar",
                    "24000",
                    "-ac",
                    "1",
                    "-c:a",
                    "pcm_s16le",
                ])
                .arg(&trim_path);

            let trim_ok = match run_command_with_cancel(
                &mut trim_cmd,
                &options.cancel,
                Duration::from_secs(30),
                "ffmpeg trim beat",
            )
            .await
            {
                Ok(o) => o.status.success() && trim_path.is_file(),
                Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
                Err(_) => false,
            };

            let (source_wav, speech_dur) = if trim_ok {
                match probe_duration_sec(&ffprobe, &trim_path, options).await {
                    Ok(d) if d >= 0.1 => (trim_path.clone(), d),
                    Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
                    _ => (aiff_path.clone(), raw_dur),
                }
            } else {
                (aiff_path.clone(), raw_dur)
            };

            let pad_before = if seg_idx == 0 { PAD_BEFORE_SEC } else { 0.0 };
            let mut pad_after = if seg_idx + 1 == normalized.len() {
                PAD_AFTER_SEC
            } else {
                INTER_BEAT_PAUSE_SEC
            };
            if is_single_beat_scene {
                pad_after = (MIN_SINGLE_CHUNK_SCENE_SEC - pad_before - speech_dur).max(pad_after);
            }

            let delay_ms = (pad_before * 1000.0).round() as u64;
            let filter = if delay_ms > 0 {
                format!("adelay={delay_ms}:all=1,apad=pad_dur={pad_after:.3}")
            } else {
                format!("apad=pad_dur={pad_after:.3}")
            };

            let mut conv_cmd = Command::new(&ffmpeg);
            conv_cmd
                .args(["-v", "error", "-y", "-i"])
                .arg(&source_wav)
                .args(["-af", &filter, "-ar", "24000", "-ac", "1", "-c:a", "pcm_s16le"])
                .arg(&wav_path);

            let conv_out = match run_command_with_cancel(
                &mut conv_cmd,
                &options.cancel,
                Duration::from_secs(30),
                "ffmpeg pad beat",
            )
            .await
            {
                Ok(o) => o,
                Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
                Err(e) => {
                    eprintln!("creator::video ffmpeg beat pad failed: {e}");
                    return Ok(None);
                }
            };
            if !conv_out.status.success() {
                return Ok(None);
            }

            let padded_dur = match probe_duration_sec(&ffprobe, &wav_path, options).await {
                Ok(d) => d.max(pad_before + speech_dur + pad_after),
                Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
                Err(_) => pad_before + speech_dur + pad_after,
            };

            let seg_start = cursor + pad_before;
            let seg_end = (seg_start + speech_dur)
                .min(cursor + padded_dur)
                .max(seg_start + 0.05);
            let orig_words: Vec<String> = seg.text.split_whitespace().map(str::to_string).collect();
            let seg_words = distribute_words(&orig_words, seg_start, seg_end);
            let seg_captions = build_captions(&seg_words);

            scene_words.extend(seg_words);
            scene_captions.extend(seg_captions);

            for target in &seg.reveals {
                scene_cues.entry(target.clone()).or_insert(seg_start);
            }
            if let Some(active) = &seg.active {
                scene_cues.entry(active.clone()).or_insert(seg_start);
            }

            scene_segments.push(SegmentTiming {
                id: seg.id.clone(),
                text: seg.text.clone(),
                start: seg_start,
                end: seg_end,
                reveals: seg.reveals.clone(),
                active: seg.active.clone(),
            });

            concat_entries.push(format!("file '{}'", concat_escape(&wav_path)));
            cursor += padded_dur;
        }

        scenes.push(SceneTiming {
            id: scene.id.clone(),
            start: scene_start,
            end: cursor,
            words: scene_words,
            cues: scene_cues,
            captions: scene_captions,
            segments: scene_segments,
        });
    }

    if concat_entries.is_empty() {
        return Ok(None);
    }

    let concat_list_path = options.work_dir.join("say_concat.txt");
    tokio::fs::write(&concat_list_path, concat_entries.join("\n"))
        .await
        .map_err(|e| format!("Failed writing say concat list: {e}"))?;

    let final_wav = options.work_dir.join("voice.wav");
    let mut concat_cmd = Command::new(&ffmpeg);
    concat_cmd
        .args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&concat_list_path)
        .args(["-ar", "24000", "-ac", "1", "-c:a", "pcm_s16le"])
        .arg(&final_wav);

    let concat_out = match run_command_with_cancel(
        &mut concat_cmd,
        &options.cancel,
        Duration::from_secs(30),
        "ffmpeg concat voice",
    )
    .await
    {
        Ok(o) => o,
        Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
        Err(e) => {
            eprintln!("creator::video ffmpeg concat failed: {e}");
            return Ok(None);
        }
    };
    if !concat_out.status.success() || !final_wav.is_file() {
        return Ok(None);
    }

    Ok(Some(VoiceTrack {
        audio_path: Some(final_wav),
        duration_sec: cursor,
        voice_source: "macos_say".to_string(),
        voice_fallback_reason: fallback_reason,
        scenes,
    }))
}

pub async fn synthesize_voice(
    storyboard: &Storyboard,
    options: &RenderOptions,
) -> Result<VoiceTrack, String> {
    if options.cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".to_string());
    }
    tokio::fs::create_dir_all(&options.work_dir)
        .await
        .map_err(|e| format!("Failed to create work directory: {e}"))?;

    let (kokoro_track, fallback_reason) = try_kokoro_voice(storyboard, options).await?;
    if let Some(track) = kokoro_track {
        return Ok(track);
    }
    if options.cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".to_string());
    }
    if let Some(track) = try_macos_say_voice(storyboard, options, fallback_reason.clone()).await? {
        return Ok(track);
    }
    if options.cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".to_string());
    }
    let mut silent = build_silent_voice_track(storyboard);
    silent.voice_fallback_reason = fallback_reason;
    Ok(silent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creator::video::storyboard::{InfographicScene, NarrationSegment, SceneLayout};

    fn sample_storyboard() -> Storyboard {
        Storyboard {
            title: "Explainer Video Pipeline".to_string(),
            subtitle: "Auto-generated plan walkthrough".to_string(),
            accent: "#6366f1".to_string(),
            scenes: vec![
                InfographicScene {
                    id: "intro".to_string(),
                    layout: SceneLayout::HeroOverview,
                    kicker: "Overview".to_string(),
                    headline: "Automatic explainer videos".to_string(),
                    summary: "Narrated animated infographics".to_string(),
                    narration: "{start}First we parse the plan. {next}Then we render a crisp narrated video with synced captions.".to_string(),
                    segments: vec![],
                    bullets: vec!["Fast".to_string()],
                    nodes: vec![],
                    edges: vec![],
                    left: None,
                    right: None,
                    cards: vec![],
                    lanes: vec![],
                    decisions: vec![],
                    checks: vec![],
                    sites: vec![],
                },
                InfographicScene {
                    id: "summary".to_string(),
                    layout: SceneLayout::VerificationSummary,
                    kicker: "Wrap Up".to_string(),
                    headline: "Ready to ship".to_string(),
                    summary: String::new(),
                    narration: "Everything passes tests.".to_string(),
                    segments: vec![],
                    bullets: vec![],
                    nodes: vec![],
                    edges: vec![],
                    left: None,
                    right: None,
                    cards: vec![],
                    lanes: vec![],
                    decisions: vec![],
                    checks: vec!["Unit tests".to_string()],
                    sites: vec![],
                },
            ],
        }
    }

    #[test]
    fn builds_per_beat_film_script_and_chunks_long_scenes() {
        let long_text = format!(
            "{} {} {} {} {}",
            "First we parse the {plan_spec} and split every long explanation into short narration beats so Kokoro stays well below its phoneme ceiling.",
            "Second we synthesize every beat in one batched model load with exact speech_start and speech_end boundaries.",
            "Third we rebuild captions using the original punctuated text so commas, periods, and capitalization remain intact.",
            "Fourth we assemble the exact scene cues directly from each beat reveal list for rock-solid synchronization.",
            "Fifth we keep trailing padding concise between beats while preserving a calm pause at the end of each scene so viewers can absorb the takeaway."
        );
        let sb = Storyboard {
            title: "Long Scene".to_string(),
            subtitle: String::new(),
            accent: "#6366f1".to_string(),
            scenes: vec![
                InfographicScene {
                    id: "arch".to_string(),
                    layout: SceneLayout::ArchitectureFlow,
                    kicker: String::new(),
                    headline: "Pipeline".to_string(),
                    summary: String::new(),
                    narration: long_text.clone(),
                    segments: vec![],
                    bullets: vec![],
                    nodes: vec![],
                    edges: vec![],
                    left: None,
                    right: None,
                    cards: vec![],
                    lanes: vec![],
                    decisions: vec![],
                    checks: vec![],
                    sites: vec![],
                },
                InfographicScene {
                    id: "done".to_string(),
                    layout: SceneLayout::VerificationSummary,
                    kicker: String::new(),
                    headline: "Done".to_string(),
                    summary: String::new(),
                    narration: "All checks pass.".to_string(),
                    segments: vec![],
                    bullets: vec![],
                    nodes: vec![],
                    edges: vec![],
                    left: None,
                    right: None,
                    cards: vec![],
                    lanes: vec![],
                    decisions: vec![],
                    checks: vec![],
                    sites: vec![],
                },
            ],
        };

        assert!(long_text.chars().count() > 600);
        let (script, planned) = build_beat_film_script(&sb);
        assert_eq!(script, build_film_script(&sb));
        assert!(planned[0].segments.len() >= 2);
        assert!(!script.contains('{'));
        assert!(!script.contains('}'));
        assert!(script.contains("## s0_arch__0__0\npad_before: 0.25\npad_after: 0.22\nmin_duration: 0\n"));
        assert!(script.contains(&format!("pad_before: 0\npad_after: {PAD_AFTER_SEC}\nmin_duration: 0\n")));
        assert!(script.contains("## s1_done__0__0\npad_before: 0.25\npad_after: 0.55\nmin_duration: 2.8\n"));

        for section in script.split("## ").skip(1) {
            let body = section.split("\n\n").nth(1).unwrap_or("").trim();
            assert!(!body.is_empty());
            assert!(body.chars().count() <= MAX_TTS_CHUNK_CHARS);
        }
    }

    #[test]
    fn assembles_beat_timings_with_exact_cues_and_punctuated_captions() {
        let sb = Storyboard {
            title: "Beats".to_string(),
            subtitle: String::new(),
            accent: "#6366f1".to_string(),
            scenes: vec![InfographicScene {
                id: "s1".to_string(),
                layout: SceneLayout::BeforeAfter,
                kicker: String::new(),
                headline: "Before vs After".to_string(),
                summary: String::new(),
                narration: String::new(),
                segments: vec![
                    NarrationSegment {
                        id: "old".to_string(),
                        text: "Old icons blur, badly.".to_string(),
                        reveals: vec!["left_col".to_string(), "left_0".to_string()],
                        active: Some("left_col".to_string()),
                    },
                    NarrationSegment {
                        id: "new".to_string(),
                        text: "New icons stay crisp!".to_string(),
                        reveals: vec!["right_col".to_string(), "left_0".to_string()],
                        active: Some("right_col".to_string()),
                    },
                ],
                bullets: vec![],
                nodes: vec![],
                edges: vec![],
                left: None,
                right: None,
                cards: vec![],
                lanes: vec![],
                decisions: vec![],
                checks: vec![],
                sites: vec![],
            }],
        };

        let (_, planned) = build_beat_film_script(&sb);
        let raw = r#"{
            "duration": 4.2,
            "scenes": [
                {
                    "id": "s0_s1__0__0",
                    "start": 0.0,
                    "end": 1.9,
                    "speech_start": 0.25,
                    "speech_end": 1.68,
                    "words": [{ "word": "old", "start": 0.25, "end": 0.5 }],
                    "cues": {}
                },
                {
                    "id": "s0_s1__1__0",
                    "start": 1.9,
                    "end": 4.2,
                    "speech_start": 1.9,
                    "speech_end": 3.65,
                    "words": [{ "word": "new", "start": 1.9, "end": 2.2 }],
                    "cues": {}
                }
            ]
        }"#;

        let track =
            assemble_beat_voice_track(raw, &planned, PathBuf::from("/tmp/voice.wav")).unwrap();
        assert_eq!(track.voice_source, "kokoro");
        assert_eq!(track.voice_fallback_reason, None);
        assert_eq!(track.scenes.len(), 1);
        let sc = &track.scenes[0];
        assert_eq!(sc.id, "s1");
        assert_eq!(sc.start, 0.0);
        assert_eq!(sc.end, 4.2);
        assert_eq!(sc.segments.len(), 2);
        assert_eq!(sc.segments[0].start, 0.25);
        assert_eq!(sc.segments[0].end, 1.68);
        assert_eq!(sc.segments[1].start, 1.9);
        assert_eq!(sc.segments[1].end, 3.65);
        assert_eq!(sc.cues["left_col"], 0.25);
        assert_eq!(sc.cues["left_0"], 0.25);
        assert_eq!(sc.cues["right_col"], 1.9);
        assert_eq!(sc.captions[0].text, "Old icons blur, badly.");
        assert_eq!(sc.captions[1].text, "New icons stay crisp!");
    }

    #[test]
    fn parses_film_timing_json_and_builds_captions() {
        let raw = r#"{
            "audio_path": "build/voice.wav",
            "duration": 4.5,
            "source": "kokoro",
            "scenes": [
                {
                    "id": "intro",
                    "start": 0.0,
                    "end": 4.5,
                    "speech_start": 0.25,
                    "speech_end": 3.85,
                    "words": [
                        { "word": "First", "start": 0.25, "end": 0.6 },
                        { "word": "we", "start": 0.6, "end": 0.8 },
                        { "word": "parse", "start": 0.8, "end": 1.2 },
                        { "word": "the", "start": 1.2, "end": 1.4 },
                        { "word": "plan.", "start": 1.4, "end": 1.9 },
                        { "word": "Then", "start": 2.0, "end": 2.3 },
                        { "word": "we", "start": 2.3, "end": 2.5 },
                        { "word": "render", "start": 2.5, "end": 3.0 },
                        { "word": "video.", "start": 3.0, "end": 3.8 }
                    ],
                    "cues": { "start": 0.25, "next": 2.0 },
                    "waveform": [0.1, 0.5]
                }
            ],
            "cues": { "start": 0.25 }
        }"#;
        let track = parse_film_timing_json(raw, PathBuf::from("/tmp/voice.wav")).unwrap();
        assert_eq!(track.voice_source, "kokoro");
        assert_eq!(track.voice_fallback_reason, None);
        assert_eq!(track.duration_sec, 4.5);
        assert_eq!(track.audio_path, Some(PathBuf::from("/tmp/voice.wav")));
        assert_eq!(track.scenes.len(), 1);
        assert!(track.scenes[0].segments.is_empty());
        assert_eq!(track.scenes[0].cues["next"], 2.0);
        assert_eq!(track.scenes[0].captions.len(), 2);
        assert_eq!(track.scenes[0].captions[0].text, "First we parse the plan.");
        assert_eq!(track.scenes[0].captions[1].text, "Then we render video.");
    }

    #[test]
    fn builds_silent_voice_track_for_legacy_and_explicit_segments() {
        let legacy = sample_storyboard();
        let track = build_silent_voice_track(&legacy);
        assert_eq!(track.voice_source, "silent");
        assert_eq!(track.voice_fallback_reason, None);
        assert!(track.audio_path.is_none());
        assert_eq!(track.scenes.len(), 2);
        assert!(track.scenes[0].end - track.scenes[0].start >= MIN_SINGLE_CHUNK_SCENE_SEC - 1e-6);
        assert!(track.scenes[1].end - track.scenes[1].start >= MIN_SINGLE_CHUNK_SCENE_SEC - 1e-6);
        assert_eq!(track.scenes[0].segments.len(), 2);
        assert!(track.scenes[0].cues["next"] > track.scenes[0].cues["start"]);
        assert!(!track.scenes[0].captions.is_empty());

        let explicit = Storyboard {
            title: "Explicit".to_string(),
            subtitle: String::new(),
            accent: "#6366f1".to_string(),
            scenes: vec![InfographicScene {
                id: "s1".to_string(),
                layout: SceneLayout::KeyChanges,
                kicker: String::new(),
                headline: "Changes".to_string(),
                summary: String::new(),
                narration: String::new(),
                segments: vec![
                    NarrationSegment {
                        id: "c0".to_string(),
                        text: "First card adds beat synthesis.".to_string(),
                        reveals: vec!["card_0".to_string()],
                        active: Some("card_0".to_string()),
                    },
                    NarrationSegment {
                        id: "c1".to_string(),
                        text: "Second card aligns captions.".to_string(),
                        reveals: vec!["card_1".to_string()],
                        active: Some("card_1".to_string()),
                    },
                ],
                bullets: vec![],
                nodes: vec![],
                edges: vec![],
                left: None,
                right: None,
                cards: vec![],
                lanes: vec![],
                decisions: vec![],
                checks: vec![],
                sites: vec![],
            }],
        };
        let explicit_track = build_silent_voice_track(&explicit);
        assert_eq!(explicit_track.scenes[0].segments.len(), 2);
        assert!(explicit_track.scenes[0].cues["card_1"] > explicit_track.scenes[0].cues["card_0"]);
        assert_eq!(
            explicit_track.scenes[0].captions[0].text,
            "First card adds beat synthesis."
        );
    }

    #[test]
    fn selects_best_macos_voice_by_quality_tier() {
        let with_premium = "\
Samantha            en_US    # Hello! My name is Samantha.
Daniel (English (UK)) en_GB    # Hello! My name is Daniel.
Zoe (Enhanced)      en_US    # Hello! My name is Zoe.
Ava (Premium)       en_US    # Hello! My name is Ava.
Anna                de_DE    # Hallo! Ich heiße Anna.
Albert              en_US    # Hello! My name is Albert.
";
        assert_eq!(
            select_best_macos_voice(with_premium),
            Some("Ava (Premium)".to_string())
        );

        let with_enhanced = "\
Samantha            en_US    # Hello! My name is Samantha.
Serena (Enhanced)   en_GB    # Hello! My name is Serena.
";
        assert_eq!(
            select_best_macos_voice(with_enhanced),
            Some("Serena (Enhanced)".to_string())
        );

        let stock_only = "\
Bad News            en_US    # Hello! My name is Bad News.
Albert              en_US    # Hello! My name is Albert.
Samantha            en_US    # Hello! My name is Samantha.
";
        assert_eq!(
            select_best_macos_voice(stock_only),
            Some("Samantha".to_string())
        );

        let no_english = "\
Anna                de_DE    # Hallo! Ich heiße Anna.
Amélie              fr_CA    # Bonjour! Je m’appelle Amélie.
";
        assert_eq!(select_best_macos_voice(no_english), None);
    }

    #[test]
    fn captions_chunk_long_sentences_cleanly() {
        let words: Vec<TimedWord> = (0..18)
            .map(|i| TimedWord {
                word: format!("word{i}"),
                start: i as f64 * 0.3,
                end: (i as f64 + 1.0) * 0.3,
            })
            .collect();
        let caps = build_captions(&words);
        assert!(caps.len() >= 2);
        assert!(caps.iter().all(|c| c.text.split_whitespace().count() <= 10));
        assert!(caps.iter().all(|c| c.end > c.start));
    }
}
