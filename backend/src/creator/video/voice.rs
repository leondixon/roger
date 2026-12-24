use crate::creator::video::renderer::{find_executable, run_command_with_cancel};
use crate::creator::video::storyboard::{parse_narration_cues, Storyboard};
use crate::creator::video::RenderOptions;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::process::Command;

const PAD_BEFORE_SEC: f64 = 0.25;
const PAD_AFTER_SEC: f64 = 0.65;
const MIN_SCENE_SEC: f64 = 3.5;
const SILENT_WPM: f64 = 155.0;
const TTS_TIMEOUT_SECS: u64 = 60;
const SAY_RATE_WPM: &str = "188";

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
pub struct SceneTiming {
    pub id: String,
    pub start: f64,
    pub end: f64,
    pub words: Vec<TimedWord>,
    pub cues: BTreeMap<String, f64>,
    pub captions: Vec<CaptionSegment>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VoiceTrack {
    pub audio_path: Option<PathBuf>,
    pub duration_sec: f64,
    pub voice_source: String,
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
    words: Vec<TimedWord>,
    #[serde(default)]
    cues: BTreeMap<String, f64>,
}

pub fn build_film_script(storyboard: &Storyboard) -> String {
    let mut out = String::new();
    for scene in &storyboard.scenes {
        if !out.is_empty() {
            out.push('\n');
        }
        let narration = scene
            .narration
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!(
            "## {}\npad_before: {}\npad_after: {}\n\n{}\n",
            scene.id, PAD_BEFORE_SEC, PAD_AFTER_SEC, narration
        ));
    }
    out
}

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
        });
    }

    let duration_sec = parsed
        .duration
        .max(scenes.last().map(|s| s.end).unwrap_or(0.0));

    Ok(VoiceTrack {
        audio_path: Some(audio_path),
        duration_sec,
        voice_source: "kokoro".to_string(),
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

fn resolve_cues(cue_indices: &[(String, usize)], words: &[TimedWord], fallback: f64) -> BTreeMap<String, f64> {
    let mut cues = BTreeMap::new();
    for (name, idx) in cue_indices {
        let t = words.get(*idx).map(|w| w.start).unwrap_or(fallback);
        cues.insert(name.clone(), t);
    }
    cues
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
        for j in i..end {
            if j > i {
                char_len += 1;
            }
            char_len += words[j].word.len();
            let count = j - i + 1;
            let w = &words[j].word;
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
        let parsed = parse_narration_cues(&scene.narration);
        let spoken_sec = (parsed.words.len() as f64 / SILENT_WPM * 60.0).max(0.8);
        let scene_dur = (PAD_BEFORE_SEC + spoken_sec + PAD_AFTER_SEC).max(MIN_SCENE_SEC);
        let speech_start = cursor + PAD_BEFORE_SEC;
        let speech_end = speech_start + spoken_sec;
        let words = distribute_words(&parsed.words, speech_start, speech_end);
        let cues = resolve_cues(&parsed.cue_word_indices, &words, speech_end);
        let captions = build_captions(&words);

        scenes.push(SceneTiming {
            id: scene.id.clone(),
            start: cursor,
            end: cursor + scene_dur,
            words,
            cues,
            captions,
        });
        cursor += scene_dur;
    }

    VoiceTrack {
        audio_path: None,
        duration_sec: cursor,
        voice_source: "silent".to_string(),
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

async fn try_kokoro_voice(
    storyboard: &Storyboard,
    options: &RenderOptions,
) -> Result<Option<VoiceTrack>, String> {
    let film_bin = options.film_bin.clone().or_else(default_film_bin);
    let models_dir = options
        .kokoro_models_dir
        .clone()
        .or_else(default_kokoro_models_dir);

    let (Some(film_bin), Some(models_dir)) = (film_bin, models_dir) else {
        return Ok(None);
    };
    if !film_bin.is_file() || !kokoro_models_ready(&models_dir) {
        return Ok(None);
    }

    let voice_dir = options.work_dir.join("film_voice");
    tokio::fs::create_dir_all(&voice_dir)
        .await
        .map_err(|e| format!("Failed to create film_voice directory: {e}"))?;

    let script_path = voice_dir.join("script.md");
    let script_content = build_film_script(storyboard);
    tokio::fs::write(&script_path, script_content)
        .await
        .map_err(|e| format!("Failed to write film script.md: {e}"))?;

    let mut cmd = Command::new(&film_bin);
    cmd.arg("voice")
        .arg(&voice_dir)
        .arg("--models-dir")
        .arg(&models_dir)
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
            eprintln!("creator::video kokoro voice skipped: {e}");
            return Ok(None);
        }
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        eprintln!(
            "creator::video kokoro voice failed ({}): {}",
            output.status,
            stderr.trim()
        );
        return Ok(None);
    }

    let timing_path = voice_dir.join("build/timing.json");
    let wav_path = voice_dir.join("build/voice.wav");
    if !timing_path.is_file() || !wav_path.is_file() {
        return Ok(None);
    }

    let timing_raw = match tokio::fs::read_to_string(&timing_path).await {
        Ok(s) => s,
        Err(e) => {
            eprintln!("creator::video failed reading timing.json: {e}");
            return Ok(None);
        }
    };

    match parse_film_timing_json(&timing_raw, wav_path) {
        Ok(track) => Ok(Some(track)),
        Err(e) => {
            eprintln!("creator::video failed parsing timing.json: {e}");
            Ok(None)
        }
    }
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
) -> Result<Option<VoiceTrack>, String> {
    let say_bin = PathBuf::from("/usr/bin/say");
    let (Some(ffmpeg), Some(ffprobe)) = (find_executable("ffmpeg"), find_executable("ffprobe"))
    else {
        return Ok(None);
    };
    if !say_bin.is_file() {
        return Ok(None);
    }

    let mut cursor = 0.0f64;
    let mut scenes = Vec::with_capacity(storyboard.scenes.len());
    let mut concat_entries = Vec::with_capacity(storyboard.scenes.len());

    for (idx, scene) in storyboard.scenes.iter().enumerate() {
        if options.cancel.load(Ordering::Relaxed) {
            return Err("Render cancelled".to_string());
        }

        let parsed = parse_narration_cues(&scene.narration);
        let text_path = options.work_dir.join(format!("say_scene_{idx}.txt"));
        let aiff_path = options.work_dir.join(format!("say_scene_{idx}.aiff"));
        let wav_path = options.work_dir.join(format!("say_scene_{idx}.wav"));

        tokio::fs::write(&text_path, &parsed.plain_text)
            .await
            .map_err(|e| format!("Failed writing say text file: {e}"))?;

        let mut say_cmd = Command::new(&say_bin);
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
            eprintln!("creator::video macOS say exited {}: {}", say_out.status, stderr.trim());
            return Ok(None);
        }

        let raw_dur = match probe_duration_sec(&ffprobe, &aiff_path, options).await {
            Ok(d) => d.max(0.2),
            Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
            Err(e) => {
                eprintln!("creator::video ffprobe failed: {e}");
                return Ok(None);
            }
        };

        let delay_ms = (PAD_BEFORE_SEC * 1000.0).round() as u64;
        let target_pad_after = (MIN_SCENE_SEC - PAD_BEFORE_SEC - raw_dur).max(PAD_AFTER_SEC);
        let filter = format!("adelay={delay_ms}:all=1,apad=pad_dur={target_pad_after:.3}");

        let mut conv_cmd = Command::new(&ffmpeg);
        conv_cmd
            .args(["-v", "error", "-y", "-i"])
            .arg(&aiff_path)
            .args(["-af", &filter, "-ar", "24000", "-ac", "1", "-c:a", "pcm_s16le"])
            .arg(&wav_path);

        let conv_out = match run_command_with_cancel(
            &mut conv_cmd,
            &options.cancel,
            Duration::from_secs(30),
            "ffmpeg pad scene",
        )
        .await
        {
            Ok(o) => o,
            Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
            Err(e) => {
                eprintln!("creator::video ffmpeg scene convert failed: {e}");
                return Ok(None);
            }
        };
        if !conv_out.status.success() {
            return Ok(None);
        }

        let padded_dur = match probe_duration_sec(&ffprobe, &wav_path, options).await {
            Ok(d) => d.max(PAD_BEFORE_SEC + raw_dur + PAD_AFTER_SEC),
            Err(e) if options.cancel.load(Ordering::Relaxed) => return Err(e),
            Err(_) => PAD_BEFORE_SEC + raw_dur + target_pad_after,
        };

        let speech_start = cursor + PAD_BEFORE_SEC;
        let speech_end = (speech_start + raw_dur).min(cursor + padded_dur);
        let words = distribute_words(&parsed.words, speech_start, speech_end);
        let cues = resolve_cues(&parsed.cue_word_indices, &words, speech_end);
        let captions = build_captions(&words);

        scenes.push(SceneTiming {
            id: scene.id.clone(),
            start: cursor,
            end: cursor + padded_dur,
            words,
            cues,
            captions,
        });
        concat_entries.push(format!("file '{}'", concat_escape(&wav_path)));
        cursor += padded_dur;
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

    if let Some(track) = try_kokoro_voice(storyboard, options).await? {
        return Ok(track);
    }
    if options.cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".to_string());
    }
    if let Some(track) = try_macos_say_voice(storyboard, options).await? {
        return Ok(track);
    }
    if options.cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".to_string());
    }
    Ok(build_silent_voice_track(storyboard))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creator::video::storyboard::{InfographicScene, SceneLayout};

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
                    bullets: vec!["Fast".to_string()],
                    nodes: vec![],
                    edges: vec![],
                    left: None,
                    right: None,
                    cards: vec![],
                    lanes: vec![],
                    decisions: vec![],
                    checks: vec![],
                },
                InfographicScene {
                    id: "summary".to_string(),
                    layout: SceneLayout::VerificationSummary,
                    kicker: "Wrap Up".to_string(),
                    headline: "Ready to ship".to_string(),
                    summary: String::new(),
                    narration: "Everything passes tests.".to_string(),
                    bullets: vec![],
                    nodes: vec![],
                    edges: vec![],
                    left: None,
                    right: None,
                    cards: vec![],
                    lanes: vec![],
                    decisions: vec![],
                    checks: vec!["Unit tests".to_string()],
                },
            ],
        }
    }

    #[test]
    fn builds_film_script_with_preserved_cues() {
        let sb = sample_storyboard();
        let script = build_film_script(&sb);
        assert!(script.contains("## intro\npad_before: 0.25\npad_after: 0.65\n"));
        assert!(script.contains("{start}First we parse the plan."));
        assert!(script.contains("{next}Then we render"));
        assert!(script.contains("## summary\npad_before: 0.25\npad_after: 0.65\n"));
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
        assert_eq!(track.duration_sec, 4.5);
        assert_eq!(track.audio_path, Some(PathBuf::from("/tmp/voice.wav")));
        assert_eq!(track.scenes.len(), 1);
        assert_eq!(track.scenes[0].cues["next"], 2.0);
        assert_eq!(track.scenes[0].captions.len(), 2);
        assert_eq!(track.scenes[0].captions[0].text, "First we parse the plan.");
        assert_eq!(track.scenes[0].captions[1].text, "Then we render video.");
    }

    #[test]
    fn builds_silent_voice_track_with_min_duration_and_cues() {
        let sb = sample_storyboard();
        let track = build_silent_voice_track(&sb);
        assert_eq!(track.voice_source, "silent");
        assert!(track.audio_path.is_none());
        assert_eq!(track.scenes.len(), 2);
        assert!(track.scenes[0].end - track.scenes[0].start >= MIN_SCENE_SEC);
        assert!(track.scenes[1].end - track.scenes[1].start >= MIN_SCENE_SEC);
        assert!(track.scenes[0].cues["next"] > track.scenes[0].cues["start"]);
        assert!(!track.scenes[0].captions.is_empty());
        for cap in &track.scenes[0].captions {
            assert!(cap.end > cap.start);
        }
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
