use parking_lot::RwLock;
use roger_core::{AccentName, Color, ResolvedTokens, ThemeMode};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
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
pub struct SlotChipColors {
    pub fg: Color,
    pub bg: Color,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThemeTokens {
    pub bg_sidebar: Color,
    pub bg_chat: Color,
    pub bg_surface: Color,
    pub bg_surface_hover: Color,
    pub bg_surface_active: Color,
    pub bg_track: Color,
    pub bg_track_active: Color,
    pub bg_composer: Color,
    pub code_bg: Color,
    pub code_header_bg: Color,
    pub code_divider: Color,
    pub code_button_bg: Color,
    pub inline_code_bg: Color,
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
    pub routing_slots: BTreeMap<String, SlotChipColors>,
    pub work_types: BTreeMap<String, BTreeMap<String, Color>>,
}

impl ThemeTokens {
    pub fn slot_colors(&self, slot: &str) -> Option<SlotChipColors> {
        self.routing_slots.get(slot).copied()
    }

    pub fn work_type_color(&self, work_type: &str, usual_slot: Option<&str>) -> Option<Color> {
        let trimmed = work_type.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("unclassified")
            || trimmed
                .get(..13)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("unclassified:"))
        {
            return None;
        }
        if let Some(slot) = usual_slot {
            if let Some(color) = self
                .work_types
                .get(slot)
                .and_then(|group| group.get(trimmed))
            {
                return Some(*color);
            }
            return self.slot_colors(slot).map(|c| c.fg);
        }
        self.work_types
            .values()
            .find_map(|group| group.get(trimmed).copied())
    }
}

#[derive(Debug, Clone, PartialEq)]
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
    code_bg: String,
    code_header_bg: String,
    code_divider: String,
    code_button_bg: String,
    inline_code_bg: String,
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
    #[serde(default)]
    routing_slots: BTreeMap<String, RawSlotChipColors>,
    #[serde(default)]
    work_types: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize)]
struct RawSlotChipColors {
    fg: String,
    bg: String,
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
        code_bg: parse_color(&format!("{prefix}.code_bg"), &raw.code_bg)?,
        code_header_bg: parse_color(&format!("{prefix}.code_header_bg"), &raw.code_header_bg)?,
        code_divider: parse_color(&format!("{prefix}.code_divider"), &raw.code_divider)?,
        code_button_bg: parse_color(&format!("{prefix}.code_button_bg"), &raw.code_button_bg)?,
        inline_code_bg: parse_color(&format!("{prefix}.inline_code_bg"), &raw.inline_code_bg)?,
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
        routing_slots: raw
            .routing_slots
            .into_iter()
            .map(|(slot, pair)| {
                let fg = parse_color(&format!("{prefix}.routing_slots.{slot}.fg"), &pair.fg)?;
                let bg = parse_color(&format!("{prefix}.routing_slots.{slot}.bg"), &pair.bg)?;
                Ok((slot, SlotChipColors { fg, bg }))
            })
            .collect::<Result<BTreeMap<_, _>, TokenError>>()?,
        work_types: raw
            .work_types
            .into_iter()
            .map(|(slot, group)| {
                let parsed = group
                    .into_iter()
                    .map(|(slug, hex)| {
                        let color =
                            parse_color(&format!("{prefix}.work_types.{slot}.{slug}"), &hex)?;
                        Ok((slug, color))
                    })
                    .collect::<Result<BTreeMap<_, _>, TokenError>>()?;
                Ok((slot, parsed))
            })
            .collect::<Result<BTreeMap<_, _>, TokenError>>()?,
    })
}

fn embedded_bundle() -> &'static TokenBundle {
    static BUNDLE: OnceLock<TokenBundle> = OnceLock::new();
    BUNDLE.get_or_init(TokenBundle::embedded)
}

pub fn slot_colors(theme: ThemeMode, slot: &str) -> Option<SlotChipColors> {
    embedded_bundle().themes.get(theme).slot_colors(slot)
}

pub fn work_type_color(
    theme: ThemeMode,
    work_type: &str,
    usual_slot: Option<&str>,
) -> Option<Color> {
    embedded_bundle()
        .themes
        .get(theme)
        .work_type_color(work_type, usual_slot)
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
            code_bg: palette.code_bg,
            code_header_bg: palette.code_header_bg,
            code_divider: palette.code_divider,
            code_button_bg: palette.code_button_bg,
            inline_code_bg: palette.inline_code_bg,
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

    fn linearize(channel: f32) -> f64 {
        let c = f64::from(channel);
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(color: Color) -> f64 {
        0.2126 * linearize(color.r) + 0.7152 * linearize(color.g) + 0.0722 * linearize(color.b)
    }

    fn composite_over(fg: Color, bg: Color) -> Color {
        let a = fg.a.clamp(0.0, 1.0);
        Color::rgb(
            fg.r * a + bg.r * (1.0 - a),
            fg.g * a + bg.g * (1.0 - a),
            fg.b * a + bg.b * (1.0 - a),
        )
    }

    fn contrast_ratio(fg: Color, bg: Color) -> f64 {
        let l1 = luminance(fg);
        let l2 = luminance(bg);
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn routing_slots_and_work_types_meet_wcag_aa_contrast() {
        let bundle = TokenBundle::embedded();
        let slots = ["easy", "medium", "hard", "hardest", "3d_build", "3d_design"];

        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = bundle.themes.get(theme);
            let surfaces = [
                ("bg_chat", palette.bg_chat),
                ("bg_surface", palette.bg_surface),
                ("bg_elevated", palette.bg_elevated),
            ];

            for slot in slots {
                let chip = palette
                    .slot_colors(slot)
                    .unwrap_or_else(|| panic!("missing slot {slot} in {theme:?}"));
                for (surface_name, bg) in surfaces {
                    let direct = contrast_ratio(chip.fg, bg);
                    assert!(
                        direct >= 4.5,
                        "slot {slot} fg on {surface_name} ({theme:?}) contrast {direct:.2} < 4.5"
                    );
                    let blended_bg = composite_over(chip.bg, bg);
                    let on_chip = contrast_ratio(chip.fg, blended_bg);
                    assert!(
                        on_chip >= 4.5,
                        "slot {slot} fg on chip over {surface_name} ({theme:?}) contrast {on_chip:.2} < 4.5"
                    );
                }
            }

            let mut wt_count = 0usize;
            for (slot, group) in &palette.work_types {
                for (slug, &color) in group {
                    wt_count += 1;
                    for (surface_name, bg) in surfaces {
                        let ratio = contrast_ratio(color, bg);
                        assert!(
                            ratio >= 4.5,
                            "work_type {slug} ({slot}) on {surface_name} ({theme:?}) contrast {ratio:.2} < 4.5"
                        );
                    }
                }
            }
            assert_eq!(wt_count, 43, "expected 43 built-in work types in {theme:?}");
        }
    }

    #[test]
    fn work_type_color_handles_unclassified_custom_and_overridden_slots() {
        assert_eq!(work_type_color(ThemeMode::Dark, "unclassified", Some("medium")), None);
        assert_eq!(
            work_type_color(ThemeMode::Dark, "unclassified:foo", Some("easy")),
            None
        );
        assert_eq!(
            work_type_color(ThemeMode::Light, "UNCLASSIFIED:bar", Some("hard")),
            None
        );

        let easy_fg = slot_colors(ThemeMode::Dark, "easy").unwrap().fg;
        let hard_fg = slot_colors(ThemeMode::Dark, "hard").unwrap().fg;
        let lookup_shade = work_type_color(ThemeMode::Dark, "lookup", Some("easy")).unwrap();
        assert_ne!(lookup_shade, easy_fg);

        assert_eq!(
            work_type_color(ThemeMode::Dark, "lookup", Some("hard")),
            Some(hard_fg)
        );
        assert_eq!(
            work_type_color(ThemeMode::Dark, "custom_slug", Some("hard")),
            Some(hard_fg)
        );
    }
}
