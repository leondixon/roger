use parking_lot::RwLock;
use roger_core::{AccentName, Color, ResolvedTokens, ThemeMode};
use serde::Deserialize;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use thiserror::Error;

pub const DEFAULT_TOKENS_TOML: &str = include_str!("../../../tokens/default.toml");

#[derive(Debug, Error)]
pub enum TokenError {
    #[error("failed to read token file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse token TOML: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("invalid color for token '{field}' ({value}): {reason}")]
    InvalidColor {
        field: String,
        value: String,
        reason: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct TokenMeta {
    pub version: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct TypographyTokens {
    pub size_2xs: f32,
    pub size_xs: f32,
    pub size_sm: f32,
    pub size_base: f32,
    pub size_ui: f32,
    pub size_md: f32,
    pub size_lg: f32,
    pub line_height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct RadiiTokens {
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub pill: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct SpacingTokens {
    pub row_h: f32,
    pub s1: f32,
    pub s2: f32,
    pub s3: f32,
    pub s4: f32,
    pub s5: f32,
    pub s6: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct MotionTokens {
    pub dur_fast_ms: u32,
    pub dur_base_ms: u32,
    pub dur_slow_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccentTokens {
    pub accent_color: Color,
    pub accent_hover: Color,
    pub accent_soft: Color,
    pub accent_border: Color,
    pub accent_text: Color,
    pub text_on_accent: Color,
    pub focus_ring: Color,
    pub unread_dot: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AccentSet {
    pub indigo: AccentTokens,
    pub blue: AccentTokens,
    pub graphite: AccentTokens,
    pub amber: AccentTokens,
}

impl AccentSet {
    pub fn get(&self, accent: AccentName) -> &AccentTokens {
        match accent {
            AccentName::Indigo => &self.indigo,
            AccentName::Blue => &self.blue,
            AccentName::Graphite => &self.graphite,
            AccentName::Amber => &self.amber,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    pub bg_sidebar: Color,
    pub bg_chat: Color,
    pub bg_surface: Color,
    pub bg_surface_hover: Color,
    pub bg_surface_active: Color,
    pub bg_track: Color,
    pub bg_track_active: Color,
    pub bg_composer: Color,
    pub bg_elevated: Color,
    pub bg_selected: Color,
    pub sidebar_row_hover: Color,
    pub glass_pill_bg: Color,
    pub border_subtle: Color,
    pub border_medium: Color,
    pub border_strong: Color,
    pub text_primary: Color,
    pub text_strong: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub spark: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub danger_fill: Color,
    pub danger_fill_hover: Color,
    pub merged: Color,
    pub ticket_triage: Color,
    pub ticket_backlog: Color,
    pub ticket_todo: Color,
    pub ticket_in_progress: Color,
    pub ticket_in_review: Color,
    pub ticket_done: Color,
    pub ticket_cancelled: Color,
    pub shadow_pop: Color,
    pub shadow_modal: Color,
    pub shadow_toast: Color,
    pub shadow_pill: Color,
    pub accents: AccentSet,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeSet {
    pub dark: ThemeTokens,
    pub light: ThemeTokens,
}

impl ThemeSet {
    pub fn get(&self, theme: ThemeMode) -> &ThemeTokens {
        match theme {
            ThemeMode::Dark => &self.dark,
            ThemeMode::Light => &self.light,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TokenBundle {
    pub meta: TokenMeta,
    pub typography: TypographyTokens,
    pub radii: RadiiTokens,
    pub spacing: SpacingTokens,
    pub motion: MotionTokens,
    pub themes: ThemeSet,
}

#[derive(Deserialize)]
struct RawTokenBundle {
    meta: TokenMeta,
    typography: TypographyTokens,
    radii: RadiiTokens,
    spacing: SpacingTokens,
    motion: MotionTokens,
    themes: RawThemeSet,
}

#[derive(Deserialize)]
struct RawThemeSet {
    dark: RawThemeTokens,
    light: RawThemeTokens,
}

#[derive(Deserialize)]
struct RawThemeTokens {
    bg_sidebar: String,
    bg_chat: String,
    bg_surface: String,
    bg_surface_hover: String,
    bg_surface_active: String,
    bg_track: String,
    bg_track_active: String,
    bg_composer: String,
    bg_elevated: String,
    bg_selected: String,
    sidebar_row_hover: String,
    glass_pill_bg: String,
    border_subtle: String,
    border_medium: String,
    border_strong: String,
    text_primary: String,
    text_strong: String,
    text_secondary: String,
    text_muted: String,
    spark: String,
    success: String,
    warning: String,
    danger: String,
    danger_fill: String,
    danger_fill_hover: String,
    merged: String,
    ticket_triage: String,
    ticket_backlog: String,
    ticket_todo: String,
    ticket_in_progress: String,
    ticket_in_review: String,
    ticket_done: String,
    ticket_cancelled: String,
    shadow_pop: String,
    shadow_modal: String,
    shadow_toast: String,
    shadow_pill: String,
    accents: RawAccentSet,
}

#[derive(Deserialize)]
struct RawAccentSet {
    #[serde(rename = "Indigo", alias = "indigo")]
    indigo: RawAccentTokens,
    #[serde(rename = "Blue", alias = "blue")]
    blue: RawAccentTokens,
    #[serde(rename = "Graphite", alias = "graphite")]
    graphite: RawAccentTokens,
    #[serde(rename = "Amber", alias = "amber")]
    amber: RawAccentTokens,
}

#[derive(Deserialize)]
struct RawAccentTokens {
    accent_color: String,
    accent_hover: String,
    accent_soft: String,
    accent_border: String,
    accent_text: String,
    text_on_accent: String,
    focus_ring: String,
    unread_dot: String,
}

fn parse_color(field: &str, value: &str) -> Result<Color, TokenError> {
    Color::parse_css(value).map_err(|reason| TokenError::InvalidColor {
        field: field.to_owned(),
        value: value.to_owned(),
        reason,
    })
}

fn parse_accent(prefix: &str, raw: RawAccentTokens) -> Result<AccentTokens, TokenError> {
    Ok(AccentTokens {
        accent_color: parse_color(&format!("{prefix}.accent_color"), &raw.accent_color)?,
        accent_hover: parse_color(&format!("{prefix}.accent_hover"), &raw.accent_hover)?,
        accent_soft: parse_color(&format!("{prefix}.accent_soft"), &raw.accent_soft)?,
        accent_border: parse_color(&format!("{prefix}.accent_border"), &raw.accent_border)?,
        accent_text: parse_color(&format!("{prefix}.accent_text"), &raw.accent_text)?,
        text_on_accent: parse_color(&format!("{prefix}.text_on_accent"), &raw.text_on_accent)?,
        focus_ring: parse_color(&format!("{prefix}.focus_ring"), &raw.focus_ring)?,
        unread_dot: parse_color(&format!("{prefix}.unread_dot"), &raw.unread_dot)?,
    })
}

fn parse_theme(prefix: &str, raw: RawThemeTokens) -> Result<ThemeTokens, TokenError> {
    Ok(ThemeTokens {
        bg_sidebar: parse_color(&format!("{prefix}.bg_sidebar"), &raw.bg_sidebar)?,
        bg_chat: parse_color(&format!("{prefix}.bg_chat"), &raw.bg_chat)?,
        bg_surface: parse_color(&format!("{prefix}.bg_surface"), &raw.bg_surface)?,
        bg_surface_hover: parse_color(&format!("{prefix}.bg_surface_hover"), &raw.bg_surface_hover)?,
        bg_surface_active: parse_color(
            &format!("{prefix}.bg_surface_active"),
            &raw.bg_surface_active,
        )?,
        bg_track: parse_color(&format!("{prefix}.bg_track"), &raw.bg_track)?,
        bg_track_active: parse_color(&format!("{prefix}.bg_track_active"), &raw.bg_track_active)?,
        bg_composer: parse_color(&format!("{prefix}.bg_composer"), &raw.bg_composer)?,
        bg_elevated: parse_color(&format!("{prefix}.bg_elevated"), &raw.bg_elevated)?,
        bg_selected: parse_color(&format!("{prefix}.bg_selected"), &raw.bg_selected)?,
        sidebar_row_hover: parse_color(
            &format!("{prefix}.sidebar_row_hover"),
            &raw.sidebar_row_hover,
        )?,
        glass_pill_bg: parse_color(&format!("{prefix}.glass_pill_bg"), &raw.glass_pill_bg)?,
        border_subtle: parse_color(&format!("{prefix}.border_subtle"), &raw.border_subtle)?,
        border_medium: parse_color(&format!("{prefix}.border_medium"), &raw.border_medium)?,
        border_strong: parse_color(&format!("{prefix}.border_strong"), &raw.border_strong)?,
        text_primary: parse_color(&format!("{prefix}.text_primary"), &raw.text_primary)?,
        text_strong: parse_color(&format!("{prefix}.text_strong"), &raw.text_strong)?,
        text_secondary: parse_color(&format!("{prefix}.text_secondary"), &raw.text_secondary)?,
        text_muted: parse_color(&format!("{prefix}.text_muted"), &raw.text_muted)?,
        spark: parse_color(&format!("{prefix}.spark"), &raw.spark)?,
        success: parse_color(&format!("{prefix}.success"), &raw.success)?,
        warning: parse_color(&format!("{prefix}.warning"), &raw.warning)?,
        danger: parse_color(&format!("{prefix}.danger"), &raw.danger)?,
        danger_fill: parse_color(&format!("{prefix}.danger_fill"), &raw.danger_fill)?,
        danger_fill_hover: parse_color(
            &format!("{prefix}.danger_fill_hover"),
            &raw.danger_fill_hover,
        )?,
        merged: parse_color(&format!("{prefix}.merged"), &raw.merged)?,
        ticket_triage: parse_color(&format!("{prefix}.ticket_triage"), &raw.ticket_triage)?,
        ticket_backlog: parse_color(&format!("{prefix}.ticket_backlog"), &raw.ticket_backlog)?,
        ticket_todo: parse_color(&format!("{prefix}.ticket_todo"), &raw.ticket_todo)?,
        ticket_in_progress: parse_color(
            &format!("{prefix}.ticket_in_progress"),
            &raw.ticket_in_progress,
        )?,
        ticket_in_review: parse_color(
            &format!("{prefix}.ticket_in_review"),
            &raw.ticket_in_review,
        )?,
        ticket_done: parse_color(&format!("{prefix}.ticket_done"), &raw.ticket_done)?,
        ticket_cancelled: parse_color(
            &format!("{prefix}.ticket_cancelled"),
            &raw.ticket_cancelled,
        )?,
        shadow_pop: parse_color(&format!("{prefix}.shadow_pop"), &raw.shadow_pop)?,
        shadow_modal: parse_color(&format!("{prefix}.shadow_modal"), &raw.shadow_modal)?,
        shadow_toast: parse_color(&format!("{prefix}.shadow_toast"), &raw.shadow_toast)?,
        shadow_pill: parse_color(&format!("{prefix}.shadow_pill"), &raw.shadow_pill)?,
        accents: AccentSet {
            indigo: parse_accent(&format!("{prefix}.accents.Indigo"), raw.accents.indigo)?,
            blue: parse_accent(&format!("{prefix}.accents.Blue"), raw.accents.blue)?,
            graphite: parse_accent(&format!("{prefix}.accents.Graphite"), raw.accents.graphite)?,
            amber: parse_accent(&format!("{prefix}.accents.Amber"), raw.accents.amber)?,
        },
    })
}

impl TokenBundle {
    pub fn embedded() -> Self {
        Self::parse_toml(DEFAULT_TOKENS_TOML).expect("embedded default.toml must be valid")
    }

    pub fn parse_toml(raw: &str) -> Result<Self, TokenError> {
        let parsed: RawTokenBundle = toml::from_str(raw)?;
        Ok(Self {
            meta: parsed.meta,
            typography: parsed.typography,
            radii: parsed.radii,
            spacing: parsed.spacing,
            motion: parsed.motion,
            themes: ThemeSet {
                dark: parse_theme("themes.dark", parsed.themes.dark)?,
                light: parse_theme("themes.light", parsed.themes.light)?,
            },
        })
    }

    pub fn resolve(&self, theme: ThemeMode, accent: AccentName, generation: u64) -> ResolvedTokens {
        let palette = self.themes.get(theme);
        let acc = palette.accents.get(accent);
        ResolvedTokens {
            theme,
            accent,
            generation,
            bg_sidebar: palette.bg_sidebar,
            bg_chat: palette.bg_chat,
            bg_surface: palette.bg_surface,
            bg_surface_hover: palette.bg_surface_hover,
            bg_surface_active: palette.bg_surface_active,
            bg_track: palette.bg_track,
            bg_track_active: palette.bg_track_active,
            bg_composer: palette.bg_composer,
            bg_elevated: palette.bg_elevated,
            bg_selected: palette.bg_selected,
            sidebar_row_hover: palette.sidebar_row_hover,
            glass_pill_bg: palette.glass_pill_bg,
            border_subtle: palette.border_subtle,
            border_medium: palette.border_medium,
            border_strong: palette.border_strong,
            text_primary: palette.text_primary,
            text_strong: palette.text_strong,
            text_secondary: palette.text_secondary,
            text_muted: palette.text_muted,
            spark: palette.spark,
            success: palette.success,
            warning: palette.warning,
            danger: palette.danger,
            danger_fill: palette.danger_fill,
            danger_fill_hover: palette.danger_fill_hover,
            merged: palette.merged,
            ticket_triage: palette.ticket_triage,
            ticket_backlog: palette.ticket_backlog,
            ticket_todo: palette.ticket_todo,
            ticket_in_progress: palette.ticket_in_progress,
            ticket_in_review: palette.ticket_in_review,
            ticket_done: palette.ticket_done,
            ticket_cancelled: palette.ticket_cancelled,
            accent_color: acc.accent_color,
            accent_hover: acc.accent_hover,
            accent_soft: acc.accent_soft,
            accent_border: acc.accent_border,
            accent_text: acc.accent_text,
            text_on_accent: acc.text_on_accent,
            focus_ring: acc.focus_ring,
            unread_dot: acc.unread_dot,
            shadow_pop: palette.shadow_pop,
            shadow_modal: palette.shadow_modal,
            shadow_toast: palette.shadow_toast,
            shadow_pill: palette.shadow_pill,
            size_2xs: self.typography.size_2xs,
            size_xs: self.typography.size_xs,
            size_sm: self.typography.size_sm,
            size_base: self.typography.size_base,
            size_ui: self.typography.size_ui,
            size_md: self.typography.size_md,
            size_lg: self.typography.size_lg,
            line_height: self.typography.line_height,
            radius_sm: self.radii.sm,
            radius_md: self.radii.md,
            radius_lg: self.radii.lg,
            radius_xl: self.radii.xl,
            radius_pill: self.radii.pill,
            row_h: self.spacing.row_h,
            space_1: self.spacing.s1,
            space_2: self.spacing.s2,
            space_3: self.spacing.s3,
            space_4: self.spacing.s4,
            space_5: self.spacing.s5,
            space_6: self.spacing.s6,
        }
    }
}

impl Default for TokenBundle {
    fn default() -> Self {
        Self::embedded()
    }
}

#[derive(Debug)]
struct TokenStoreInner {
    bundle: TokenBundle,
    path: Option<PathBuf>,
    last_modified: Option<SystemTime>,
    last_raw: Option<String>,
    generation: u64,
}

#[derive(Debug)]
pub struct TokenStore {
    inner: RwLock<TokenStoreInner>,
}

fn read_file_snapshot(path: &Path) -> Result<(String, Option<SystemTime>), TokenError> {
    let modified = std::fs::metadata(path)
        .map_err(|source| TokenError::Io {
            path: path.to_path_buf(),
            source,
        })?
        .modified()
        .ok();
    let raw = std::fs::read_to_string(path).map_err(|source| TokenError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    Ok((raw, modified))
}

impl TokenStore {
    pub fn embedded() -> Self {
        Self {
            inner: RwLock::new(TokenStoreInner {
                bundle: TokenBundle::embedded(),
                path: None,
                last_modified: None,
                last_raw: None,
                generation: 1,
            }),
        }
    }

    pub fn from_path(path: impl Into<PathBuf>) -> Result<Self, TokenError> {
        let path = path.into();
        let (raw, modified) = read_file_snapshot(&path)?;
        let bundle = TokenBundle::parse_toml(&raw)?;
        Ok(Self {
            inner: RwLock::new(TokenStoreInner {
                bundle,
                path: Some(path),
                last_modified: modified,
                last_raw: Some(raw),
                generation: 1,
            }),
        })
    }

    pub fn from_path_or_default(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        match Self::from_path(&path) {
            Ok(store) => store,
            Err(_) => Self {
                inner: RwLock::new(TokenStoreInner {
                    bundle: TokenBundle::embedded(),
                    path: Some(path),
                    last_modified: None,
                    last_raw: None,
                    generation: 1,
                }),
            },
        }
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.inner.read().path.clone()
    }

    pub fn generation(&self) -> u64 {
        self.inner.read().generation
    }

    pub fn bundle(&self) -> TokenBundle {
        self.inner.read().bundle.clone()
    }

    pub fn resolve(&self, theme: ThemeMode, accent: AccentName) -> ResolvedTokens {
        let guard = self.inner.read();
        guard.bundle.resolve(theme, accent, guard.generation)
    }

    pub fn reload_if_changed(&self) -> Result<bool, TokenError> {
        let (path, prev_raw, prev_modified) = {
            let guard = self.inner.read();
            let Some(path) = guard.path.clone() else {
                return Ok(false);
            };
            (path, guard.last_raw.clone(), guard.last_modified)
        };

        let (raw, modified) = match read_file_snapshot(&path) {
            Ok(snapshot) => snapshot,
            Err(TokenError::Io { source, .. })
                if source.kind() == ErrorKind::NotFound && prev_raw.is_none() =>
            {
                return Ok(false);
            }
            Err(err) => return Err(err),
        };

        if prev_raw.as_deref() == Some(raw.as_str()) {
            if modified != prev_modified {
                self.inner.write().last_modified = modified;
            }
            return Ok(false);
        }

        let bundle = TokenBundle::parse_toml(&raw)?;
        let mut guard = self.inner.write();
        if guard.last_raw.as_deref() == Some(raw.as_str()) {
            guard.last_modified = modified;
            return Ok(false);
        }
        guard.bundle = bundle;
        guard.last_modified = modified;
        guard.last_raw = Some(raw);
        guard.generation += 1;
        Ok(true)
    }

    pub fn force_reload(&self) -> Result<u64, TokenError> {
        let path = self.inner.read().path.clone();
        match path {
            Some(path) => {
                let (raw, modified) = read_file_snapshot(&path)?;
                let bundle = TokenBundle::parse_toml(&raw)?;
                let mut guard = self.inner.write();
                guard.bundle = bundle;
                guard.last_modified = modified;
                guard.last_raw = Some(raw);
                guard.generation += 1;
                Ok(guard.generation)
            }
            None => {
                let bundle = TokenBundle::parse_toml(DEFAULT_TOKENS_TOML)?;
                let mut guard = self.inner.write();
                guard.bundle = bundle;
                guard.generation += 1;
                Ok(guard.generation)
            }
        }
    }
}

impl Default for TokenStore {
    fn default() -> Self {
        Self::embedded()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_token_path(label: &str) -> PathBuf {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "roger-tokens-test-{}-{}-{}.toml",
            label,
            std::process::id(),
            seq
        ))
    }

    fn assert_color_eq(actual: Color, expected_css: &str) {
        let expected = Color::parse_css(expected_css).expect("test css color must parse");
        assert!(
            (actual.r - expected.r).abs() < 0.001
                && (actual.g - expected.g).abs() < 0.001
                && (actual.b - expected.b).abs() < 0.001
                && (actual.a - expected.a).abs() < 0.001,
            "color mismatch: actual={actual:?} expected={expected:?} ({expected_css})"
        );
    }

    #[test]
    fn embedded_tokens_resolve_all_eight_combinations() {
        let bundle = TokenBundle::parse_toml(DEFAULT_TOKENS_TOML).unwrap();
        assert_eq!(bundle.meta.version, 1);
        assert_eq!(bundle.motion.dur_fast_ms, 100);
        assert_eq!(bundle.motion.dur_base_ms, 180);
        assert_eq!(bundle.motion.dur_slow_ms, 280);

        let store = TokenStore::embedded();
        assert_eq!(store.generation(), 1);
        assert!(store.path().is_none());

        let expected_accents = [
            (
                ThemeMode::Dark,
                AccentName::Indigo,
                "#08090a",
                "#101012",
                "#5e6ad2",
                "#8c95ee",
                "#ffffff",
            ),
            (
                ThemeMode::Dark,
                AccentName::Blue,
                "#08090a",
                "#101012",
                "#1a73e8",
                "#7ab3fa",
                "#ffffff",
            ),
            (
                ThemeMode::Dark,
                AccentName::Graphite,
                "#08090a",
                "#101012",
                "#636366",
                "#c2c2c7",
                "#ffffff",
            ),
            (
                ThemeMode::Dark,
                AccentName::Amber,
                "#08090a",
                "#101012",
                "#d99b52",
                "#e6b57a",
                "#141210",
            ),
            (
                ThemeMode::Light,
                AccentName::Indigo,
                "#f4f5f7",
                "#ffffff",
                "#5e6ad2",
                "#4652bd",
                "#ffffff",
            ),
            (
                ThemeMode::Light,
                AccentName::Blue,
                "#f4f5f7",
                "#ffffff",
                "#1a73e8",
                "#1662c4",
                "#ffffff",
            ),
            (
                ThemeMode::Light,
                AccentName::Graphite,
                "#f4f5f7",
                "#ffffff",
                "#636366",
                "#48484c",
                "#ffffff",
            ),
            (
                ThemeMode::Light,
                AccentName::Amber,
                "#f4f5f7",
                "#ffffff",
                "#9c6118",
                "#8a5414",
                "#ffffff",
            ),
        ];

        for (theme, accent, bg_sidebar, bg_chat, accent_color, accent_text, text_on_accent) in
            expected_accents
        {
            let resolved = store.resolve(theme, accent);
            assert_eq!(resolved.theme, theme);
            assert_eq!(resolved.accent, accent);
            assert_eq!(resolved.generation, 1);

            assert_color_eq(resolved.bg_sidebar, bg_sidebar);
            assert_color_eq(resolved.bg_chat, bg_chat);
            assert_color_eq(resolved.accent_color, accent_color);
            assert_color_eq(resolved.accent_text, accent_text);
            assert_color_eq(resolved.text_on_accent, text_on_accent);

            assert_eq!(resolved.size_2xs, 10.0);
            assert_eq!(resolved.size_xs, 11.0);
            assert_eq!(resolved.size_sm, 12.0);
            assert_eq!(resolved.size_base, 13.0);
            assert_eq!(resolved.size_ui, 13.5);
            assert_eq!(resolved.size_md, 14.0);
            assert_eq!(resolved.size_lg, 16.0);
            assert_eq!(resolved.line_height, 1.45);
            assert_eq!(resolved.radius_sm, 6.0);
            assert_eq!(resolved.radius_md, 8.0);
            assert_eq!(resolved.radius_lg, 12.0);
            assert_eq!(resolved.radius_xl, 18.0);
            assert_eq!(resolved.radius_pill, 24.0);
            assert_eq!(resolved.row_h, 32.0);
            assert_eq!(resolved.space_1, 4.0);
            assert_eq!(resolved.space_2, 8.0);
            assert_eq!(resolved.space_3, 12.0);
            assert_eq!(resolved.space_4, 16.0);
            assert_eq!(resolved.space_5, 20.0);
            assert_eq!(resolved.space_6, 24.0);

            let from_bundle = bundle.resolve(theme, accent, 42);
            assert_eq!(from_bundle.generation, 42);
            assert_eq!(from_bundle.bg_sidebar, resolved.bg_sidebar);
            assert_eq!(from_bundle.accent_color, resolved.accent_color);
        }

        let dark_indigo = store.resolve(ThemeMode::Dark, AccentName::Indigo);
        assert_color_eq(dark_indigo.text_primary, "#eef0f2");
        assert_color_eq(dark_indigo.spark, "#d99b52");
        assert_color_eq(dark_indigo.border_subtle, "rgba(255, 255, 255, 0.068)");
        assert_color_eq(dark_indigo.bg_selected, "rgba(255, 255, 255, 0.065)");

        let light_amber = store.resolve(ThemeMode::Light, AccentName::Amber);
        assert_color_eq(light_amber.text_primary, "#17181c");
        assert_color_eq(light_amber.spark, "#9e651d");
        assert_color_eq(light_amber.accent_hover, "#84510f");
        assert_color_eq(light_amber.border_subtle, "rgba(0, 0, 0, 0.075)");
    }

    #[test]
    fn hot_reload_updates_accent_color_and_bumps_generation() {
        let path = temp_token_path("hot-reload");
        std::fs::write(&path, DEFAULT_TOKENS_TOML).unwrap();

        let store = TokenStore::from_path(&path).unwrap();
        assert_eq!(store.generation(), 1);
        assert_color_eq(
            store.resolve(ThemeMode::Dark, AccentName::Indigo).accent_color,
            "#5e6ad2",
        );

        assert!(!store.reload_if_changed().unwrap());
        assert_eq!(store.generation(), 1);

        let updated = DEFAULT_TOKENS_TOML.replacen(
            "accent_color = \"#5e6ad2\"",
            "accent_color = \"#ff3366\"",
            1,
        );
        std::fs::write(&path, &updated).unwrap();

        assert!(store.reload_if_changed().unwrap());
        assert_eq!(store.generation(), 2);
        let resolved = store.resolve(ThemeMode::Dark, AccentName::Indigo);
        assert_eq!(resolved.generation, 2);
        assert_color_eq(resolved.accent_color, "#ff3366");

        assert!(!store.reload_if_changed().unwrap());
        assert_eq!(store.generation(), 2);

        let forced_gen = store.force_reload().unwrap();
        assert_eq!(forced_gen, 3);
        assert_eq!(store.generation(), 3);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn invalid_reload_preserves_previous_tokens() {
        let path = temp_token_path("invalid-reload");
        std::fs::write(&path, DEFAULT_TOKENS_TOML).unwrap();

        let store = TokenStore::from_path(&path).unwrap();
        assert_eq!(store.generation(), 1);

        std::fs::write(&path, "not valid toml = [").unwrap();
        let err = store.reload_if_changed().unwrap_err();
        assert!(matches!(err, TokenError::Toml(_)));
        assert_eq!(store.generation(), 1);
        assert_color_eq(
            store.resolve(ThemeMode::Dark, AccentName::Indigo).accent_color,
            "#5e6ad2",
        );

        let bad_color = DEFAULT_TOKENS_TOML.replacen(
            "accent_color = \"#5e6ad2\"",
            "accent_color = \"not-a-color\"",
            1,
        );
        std::fs::write(&path, bad_color).unwrap();
        let err = store.reload_if_changed().unwrap_err();
        assert!(matches!(err, TokenError::InvalidColor { .. }));
        assert_eq!(store.generation(), 1);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn missing_path_errors_and_or_default_falls_back_then_hot_loads() {
        let path = temp_token_path("missing-fallback");
        let _ = std::fs::remove_file(&path);

        let err = TokenStore::from_path(&path).unwrap_err();
        assert!(matches!(err, TokenError::Io { .. }));

        let store = TokenStore::from_path_or_default(&path);
        assert_eq!(store.generation(), 1);
        assert_color_eq(
            store.resolve(ThemeMode::Dark, AccentName::Indigo).accent_color,
            "#5e6ad2",
        );
        assert!(!store.reload_if_changed().unwrap());

        let custom = DEFAULT_TOKENS_TOML.replacen(
            "accent_color = \"#5e6ad2\"",
            "accent_color = \"#22c55e\"",
            1,
        );
        std::fs::write(&path, custom).unwrap();

        assert!(store.reload_if_changed().unwrap());
        assert_eq!(store.generation(), 2);
        assert_color_eq(
            store.resolve(ThemeMode::Dark, AccentName::Indigo).accent_color,
            "#22c55e",
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn token_store_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<TokenStore>();
        assert_send_sync::<TokenBundle>();
    }
}
