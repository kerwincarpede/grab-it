use std::{
    collections::BTreeMap,
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    hotkeys::Hotkeys,
    keychain::{KeyStore, KeyStoreError, OsKeyStore},
};

pub const SETTINGS_FILE: &str = "settings.json";
pub const DEFAULT_FOLDER_NAME: &str = "Grab-it";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum AfterCapture {
    #[default]
    QuickAccess,
    Editor,
    Nothing,
}

pub const DEFAULT_AI_ENDPOINT: &str = "http://localhost:11434/v1";
pub const DEFAULT_AI_MODEL: &str = "qwen3-vl:4b";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum AiProvider {
    ClaudeCode,
    Codex,
    Endpoint,
}

fn lenient_provider<'de, D>(deserializer: D) -> Result<Option<AiProvider>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ApiKeyStorage {
    Keychain,
    Locked,
    #[default]
    SettingsFile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct AiSettings {
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automatic_descriptions: Option<bool>,
    #[serde(deserialize_with = "lenient_provider")]
    #[specta(type = Option<AiProvider>)]
    pub provider: Option<AiProvider>,
    pub endpoint: String,
    pub model: String,
    pub claude_model: String,
    pub codex_model: String,
    pub api_key: Option<String>,
    pub new_captures_only: bool,
    pub tidy_text: bool,
    pub notice_pending: bool,
    #[serde(skip_deserializing)]
    pub api_key_storage: ApiKeyStorage,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            automatic_descriptions: None,
            provider: None,
            endpoint: DEFAULT_AI_ENDPOINT.into(),
            model: DEFAULT_AI_MODEL.into(),
            claude_model: CLAUDE_CODE_MODEL.into(),
            codex_model: String::new(),
            api_key: None,
            new_captures_only: true,
            tidy_text: true,
            notice_pending: false,
            api_key_storage: ApiKeyStorage::default(),
        }
    }
}

pub const CLAUDE_CODE_MODEL: &str = "haiku";
const MAX_CLI_MODEL_CHARS: usize = 100;

fn clean_model(model: &str) -> String {
    model
        .trim()
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '"' && *ch != '\'')
        .take(MAX_CLI_MODEL_CHARS)
        .collect()
}

impl AiSettings {
    pub fn describes(&self) -> bool {
        self.enabled && self.automatic_descriptions.unwrap_or(true)
    }

    pub fn tidies_text(&self) -> bool {
        self.enabled && self.tidy_text
    }

    pub fn provider(&self) -> AiProvider {
        self.provider.unwrap_or(AiProvider::Endpoint)
    }

    pub fn claude_model(&self) -> String {
        let model = clean_model(&self.claude_model);
        if model.is_empty() {
            CLAUDE_CODE_MODEL.into()
        } else {
            model
        }
    }

    pub fn codex_model(&self) -> Option<String> {
        Some(clean_model(&self.codex_model)).filter(|model| !model.is_empty())
    }

    pub fn model_label(&self) -> String {
        match self.provider() {
            AiProvider::ClaudeCode => format!("claude-code/{}", self.claude_model()),
            AiProvider::Codex => match self.codex_model() {
                Some(model) => format!("codex/{model}"),
                None => "codex".into(),
            },
            AiProvider::Endpoint => self.model.clone(),
        }
    }

    pub fn validated(&self) -> Result<Self, SettingsError> {
        let endpoint = self.endpoint.trim().trim_end_matches('/').to_owned();
        let model = self.model.trim().to_owned();
        let api_key = self
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .map(str::to_owned);
        if self.enabled && self.provider() == AiProvider::Endpoint {
            let lower = endpoint.to_ascii_lowercase();
            if !(lower.starts_with("http://") || lower.starts_with("https://")) {
                return Err(SettingsError::Invalid(format!(
                    "The AI endpoint must start with http:// or https://, not `{endpoint}`."
                )));
            }
            if model.is_empty() {
                return Err(SettingsError::Invalid("Choose an AI model.".into()));
            }
        }
        Ok(Self {
            enabled: self.enabled,
            automatic_descriptions: self.automatic_descriptions,
            provider: self.provider,
            endpoint,
            model,
            claude_model: clean_model(&self.claude_model),
            codex_model: clean_model(&self.codex_model),
            api_key,
            new_captures_only: self.new_captures_only,
            tidy_text: self.tidy_text,
            notice_pending: self.notice_pending,
            api_key_storage: self.api_key_storage,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub after_capture: AfterCapture,
    pub copy_to_clipboard: bool,
    #[serde(default)]
    pub ai: AiSettings,
    #[serde(default)]
    pub region_toolbar: bool,
    #[serde(default)]
    pub toolbar_tick: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            after_capture: AfterCapture::default(),
            copy_to_clipboard: true,
            ai: AiSettings::default(),
            region_toolbar: false,
            toolbar_tick: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PreferencesUpdate {
    pub after_capture: AfterCapture,
    pub copy_to_clipboard: bool,
    #[serde(default)]
    pub ai: Option<AiSettings>,
    #[serde(default)]
    pub region_toolbar: Option<bool>,
    #[serde(default)]
    pub toolbar_tick: Option<bool>,
}

impl PreferencesUpdate {
    fn apply_to(self, current: &Preferences) -> Preferences {
        Preferences {
            after_capture: self.after_capture,
            copy_to_clipboard: self.copy_to_clipboard,
            ai: self.ai.unwrap_or_else(|| current.ai.clone()),
            region_toolbar: self.region_toolbar.unwrap_or(current.region_toolbar),
            toolbar_tick: self.toolbar_tick.unwrap_or(current.toolbar_tick),
        }
    }
}

impl From<Preferences> for PreferencesUpdate {
    fn from(preferences: Preferences) -> Self {
        Self {
            after_capture: preferences.after_capture,
            copy_to_clipboard: preferences.copy_to_clipboard,
            ai: Some(preferences.ai),
            region_toolbar: Some(preferences.region_toolbar),
            toolbar_tick: Some(preferences.toolbar_tick),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EditorPreferences {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlighter_color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub widths: BTreeMap<String, u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_background: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blur_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_backdrop: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_pointer: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backdrop_presets: Vec<BackdropPreset>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub favorite_colors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_size: Option<(u32, u32)>,
}

pub const MAX_BACKDROP_PRESETS: usize = 24;

pub const MAX_FAVORITE_COLORS: usize = 8;

fn keep_favorite_colors<'a>(colors: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for color in colors {
        if !is_hex_color(color) {
            continue;
        }
        let color = color.to_ascii_lowercase();
        if !kept.contains(&color) {
            kept.push(color);
        }
        if kept.len() == MAX_FAVORITE_COLORS {
            break;
        }
    }
    kept
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BackdropPreset {
    pub id: String,
    pub name: String,
    pub backdrop: serde_json::Value,
}

impl BackdropPreset {
    fn from_stored(value: &serde_json::Value) -> Option<Self> {
        let text = |key: &str| value.get(key)?.as_str().map(str::to_owned);
        let backdrop = value
            .get("backdrop")
            .filter(|backdrop| backdrop.is_object())?;
        Some(Self {
            id: text("id")?,
            name: text("name")?,
            backdrop: backdrop.clone(),
        })
    }

    fn keep(presets: Vec<Self>) -> Vec<Self> {
        presets
            .into_iter()
            .filter(|preset| preset.backdrop.is_object())
            .take(MAX_BACKDROP_PRESETS)
            .collect()
    }
}

fn changed<T: Clone + PartialEq>(stored: &T, before: &T, now: T) -> T {
    if now == *before { stored.clone() } else { now }
}

impl EditorPreferences {
    fn with_changes(&self, before: &Self, now: Self) -> Self {
        let mut widths = self.widths.clone();
        widths.retain(|tool, _| now.widths.contains_key(tool) || !before.widths.contains_key(tool));
        for (tool, width) in &now.widths {
            if before.widths.get(tool) != Some(width) {
                widths.insert(tool.clone(), *width);
            }
        }
        let (text_background, text_style) = changed(
            &(self.text_background, self.text_style.clone()),
            &(before.text_background, before.text_style.clone()),
            (now.text_background, now.text_style),
        );
        Self {
            color: changed(&self.color, &before.color, now.color),
            highlighter_color: changed(
                &self.highlighter_color,
                &before.highlighter_color,
                now.highlighter_color,
            ),
            tool: changed(&self.tool, &before.tool, now.tool),
            widths,
            fill: changed(&self.fill, &before.fill, now.fill),
            text_background,
            text_style,
            blur_mode: changed(&self.blur_mode, &before.blur_mode, now.blur_mode),
            stamp: changed(&self.stamp, &before.stamp, now.stamp),
            backdrop: changed(&self.backdrop, &before.backdrop, now.backdrop),
            ..self.clone()
        }
    }

    fn from_stored(value: serde_json::Value) -> Self {
        let text = |key: &str| {
            value
                .get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        let flag = |key: &str| value.get(key).and_then(serde_json::Value::as_bool);
        let widths = value
            .get("widths")
            .and_then(serde_json::Value::as_object)
            .map(|widths| {
                widths
                    .iter()
                    .filter_map(|(tool, width)| {
                        let width = u32::try_from(width.as_u64()?).ok()?;
                        Some((tool.clone(), width))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            color: text("color"),
            highlighter_color: text("highlighterColor"),
            tool: text("tool"),
            widths,
            fill: flag("fill"),
            text_background: flag("textBackground"),
            text_style: text("textStyle"),
            blur_mode: text("blurMode"),
            stamp: text("stamp"),
            backdrop: value
                .get("backdrop")
                .filter(|backdrop| backdrop.is_object())
                .cloned(),
            auto_backdrop: flag("autoBackdrop"),
            show_pointer: flag("showPointer"),
            backdrop_presets: value
                .get("backdropPresets")
                .and_then(serde_json::Value::as_array)
                .map(|presets| {
                    presets
                        .iter()
                        .filter_map(BackdropPreset::from_stored)
                        .take(MAX_BACKDROP_PRESETS)
                        .collect()
                })
                .unwrap_or_default(),
            favorite_colors: value
                .get("favoriteColors")
                .and_then(serde_json::Value::as_array)
                .map(|colors| {
                    keep_favorite_colors(colors.iter().filter_map(serde_json::Value::as_str))
                })
                .unwrap_or_default(),
            window_size: value
                .get("windowSize")
                .and_then(|size| serde_json::from_value(size.clone()).ok()),
        }
    }
}

pub const MIN_TEXT_SCALE: u32 = 85;
pub const MAX_TEXT_SCALE: u32 = 130;
pub const DEFAULT_TEXT_SCALE: u32 = 110;

pub const TEXT_SCALE_STEP: u32 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum TextSizeStep {
    Bigger,
    Smaller,
    Reset,
}

fn clamp_text_scale(percent: u32) -> u32 {
    percent.clamp(MIN_TEXT_SCALE, MAX_TEXT_SCALE)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum PopupCorner {
    BottomLeft,
    #[default]
    BottomRight,
    TopLeft,
    TopRight,
}

pub const MAX_POPUP_SECONDS: u32 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct Appearance {
    pub text_scale: u32,
    pub hub_scale: u32,
    pub popup_corner: PopupCorner,
    pub popup_seconds: u32,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            text_scale: DEFAULT_TEXT_SCALE,
            hub_scale: DEFAULT_TEXT_SCALE,
            popup_corner: PopupCorner::BottomRight,
            popup_seconds: 8,
        }
    }
}

impl Appearance {
    pub fn zoom(&self) -> f64 {
        f64::from(clamp_text_scale(self.text_scale)) / 100.0
    }

    pub fn stepped(self, step: TextSizeStep) -> Self {
        let scale = clamp_text_scale(self.text_scale);
        let text_scale = match step {
            TextSizeStep::Bigger => (scale / TEXT_SCALE_STEP + 1) * TEXT_SCALE_STEP,
            TextSizeStep::Smaller => {
                scale.div_ceil(TEXT_SCALE_STEP).saturating_sub(1) * TEXT_SCALE_STEP
            }
            TextSizeStep::Reset => DEFAULT_TEXT_SCALE,
        };
        Self {
            text_scale: clamp_text_scale(text_scale),
            ..self
        }
    }

    pub fn hub_zoom(&self) -> f64 {
        f64::from(clamp_text_scale(self.hub_scale)) / 100.0
    }

    fn from_stored(value: serde_json::Value) -> Self {
        let defaults = Self::default();
        let field = |key: &str| value.get(key).cloned();
        Self {
            text_scale: field("textScale")
                .and_then(|v| v.as_u64())
                .map(|percent| clamp_text_scale(percent.min(u64::from(u32::MAX)) as u32))
                .unwrap_or(defaults.text_scale),
            hub_scale: field("hubScale")
                .and_then(|v| v.as_u64())
                .map(|percent| clamp_text_scale(percent.min(u64::from(u32::MAX)) as u32))
                .unwrap_or(defaults.hub_scale),
            popup_corner: field("popupCorner")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(defaults.popup_corner),
            popup_seconds: field("popupSeconds")
                .and_then(|v| v.as_u64())
                .map(|seconds| seconds.min(u64::from(MAX_POPUP_SECONDS)) as u32)
                .unwrap_or(defaults.popup_seconds),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RecordingFormat {
    Gif,
    #[default]
    Mp4,
}

impl RecordingFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Gif => "gif",
            Self::Mp4 => "mp4",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RecordingQuality {
    Low,
    Medium,
    #[default]
    High,
}

impl RecordingQuality {
    pub fn bits_per_pixel(self) -> f64 {
        match self {
            Self::Low => 0.05,
            Self::Medium => 0.1,
            Self::High => 0.2,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RecordingSize {
    #[default]
    Standard,
    Full,
}

impl RecordingSize {
    pub fn max_width(self) -> u32 {
        match self {
            Self::Standard => 1920,
            Self::Full => 3840,
        }
    }
}

pub const RECORDING_FPS: [u32; 2] = [30, 60];

pub const RECORDING_COUNTDOWNS: [u32; 4] = [0, 3, 5, 10];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RecordingAudio {
    #[default]
    None,
    Microphone,
    System,
    Both,
}

impl RecordingAudio {
    pub fn microphone(self) -> bool {
        matches!(self, Self::Microphone | Self::Both)
    }

    pub fn system(self) -> bool {
        matches!(self, Self::System | Self::Both)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum WebcamShape {
    #[default]
    #[serde(alias = "rounded")]
    Squircle,
    Round,
    Arch,
    Pill,
    Wide,
    Blob,
}

impl WebcamShape {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Squircle => "squircle",
            Self::Round => "round",
            Self::Arch => "arch",
            Self::Pill => "pill",
            Self::Wide => "wide",
            Self::Blob => "blob",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum WebcamBackground {
    #[default]
    None,
    Blur,
    Color,
}

impl WebcamBackground {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Blur => "blur",
            Self::Color => "color",
        }
    }
}

pub const DEFAULT_WEBCAM_BACKGROUND_COLOR: &str = "#202124";
pub const DEFAULT_WEBCAM_BLUR: u8 = 50;
pub const MAX_WEBCAM_BLUR: u8 = 100;

fn is_hex_color(color: &str) -> bool {
    color.len() == 7 && color.starts_with('#') && color[1..].chars().all(|c| c.is_ascii_hexdigit())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum RecordingSource {
    #[default]
    Region,
    Window,
    Screen,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct RecordingSettings {
    pub format: RecordingFormat,
    pub quality: RecordingQuality,
    pub size: RecordingSize,
    pub fps: u32,
    pub show_cursor: bool,
    pub show_clicks: bool,
    pub show_keystrokes: bool,
    pub audio: RecordingAudio,
    pub microphone: Option<String>,
    pub remove_noise: bool,
    pub show_webcam: bool,
    pub camera: Option<String>,
    pub webcam_shape: WebcamShape,
    pub mirror_webcam: bool,
    pub webcam_background: WebcamBackground,
    pub webcam_background_color: String,
    pub webcam_blur: u8,
    pub countdown: u32,
    pub source: RecordingSource,
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            format: RecordingFormat::default(),
            quality: RecordingQuality::default(),
            size: RecordingSize::default(),
            fps: RECORDING_FPS[0],
            show_cursor: true,
            show_clicks: false,
            show_keystrokes: false,
            audio: RecordingAudio::default(),
            microphone: None,
            remove_noise: false,
            show_webcam: false,
            camera: None,
            webcam_shape: WebcamShape::default(),
            mirror_webcam: true,
            webcam_background: WebcamBackground::default(),
            webcam_background_color: DEFAULT_WEBCAM_BACKGROUND_COLOR.into(),
            webcam_blur: DEFAULT_WEBCAM_BLUR,
            countdown: 0,
            source: RecordingSource::default(),
        }
    }
}

impl RecordingSettings {
    fn from_stored(value: serde_json::Value) -> Self {
        let defaults = Self::default();
        let field = |key: &str| value.get(key).cloned();
        Self {
            format: field("format")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(defaults.format),
            quality: field("quality")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(defaults.quality),
            size: field("size")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(defaults.size),
            fps: field("fps")
                .and_then(|v| serde_json::from_value::<u32>(v).ok())
                .filter(|fps| RECORDING_FPS.contains(fps))
                .unwrap_or(defaults.fps),
            show_cursor: field("showCursor")
                .and_then(|v| v.as_bool())
                .unwrap_or(defaults.show_cursor),
            show_clicks: field("showClicks")
                .and_then(|v| v.as_bool())
                .unwrap_or(defaults.show_clicks),
            show_keystrokes: field("showKeystrokes")
                .and_then(|v| v.as_bool())
                .unwrap_or(defaults.show_keystrokes),
            audio: field("audio")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(defaults.audio),
            microphone: field("microphone")
                .and_then(|v| v.as_str().map(str::to_owned))
                .filter(|name| !name.is_empty()),
            remove_noise: field("removeNoise")
                .and_then(|v| v.as_bool())
                .unwrap_or(defaults.remove_noise),
            show_webcam: field("showWebcam")
                .and_then(|v| v.as_bool())
                .unwrap_or(defaults.show_webcam),
            camera: field("camera")
                .and_then(|v| v.as_str().map(str::to_owned))
                .filter(|id| !id.is_empty()),
            webcam_shape: field("webcamShape")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(defaults.webcam_shape),
            mirror_webcam: field("mirrorWebcam")
                .and_then(|v| v.as_bool())
                .unwrap_or(defaults.mirror_webcam),
            webcam_background: field("webcamBackground")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(defaults.webcam_background),
            webcam_background_color: field("webcamBackgroundColor")
                .and_then(|v| v.as_str().map(str::to_ascii_lowercase))
                .filter(|color| is_hex_color(color))
                .unwrap_or(defaults.webcam_background_color),
            webcam_blur: field("webcamBlur")
                .and_then(|v| serde_json::from_value::<u8>(v).ok())
                .filter(|blur| (1..=MAX_WEBCAM_BLUR).contains(blur))
                .unwrap_or(defaults.webcam_blur),
            countdown: field("countdown")
                .and_then(|v| serde_json::from_value::<u32>(v).ok())
                .filter(|seconds| RECORDING_COUNTDOWNS.contains(seconds))
                .unwrap_or(defaults.countdown),
            source: field("source")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or(defaults.source),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Removal {
    #[default]
    Trash,
    Permanent,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct Retention {
    pub image: Option<u32>,
    pub gif: Option<u32>,
    pub video: Option<u32>,
    pub removal: Removal,
}

impl Retention {
    pub fn days(&self, kind: crate::library::ShotKind) -> Option<u32> {
        match kind {
            crate::library::ShotKind::Image => self.image,
            crate::library::ShotKind::Gif => self.gif,
            crate::library::ShotKind::Video => self.video,
        }
    }

    fn from_stored(value: serde_json::Value) -> Self {
        let defaults = Self::default();
        let days = |key: &str| {
            value
                .get(key)
                .and_then(|v| serde_json::from_value::<u32>(v.clone()).ok())
                .filter(|days| *days > 0)
        };
        Self {
            image: days("image"),
            gif: days("gif"),
            video: days("video"),
            removal: value
                .get("removal")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or(defaults.removal),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct PermissionSetup {
    pub asked: bool,
    pub resume: bool,
}

impl PermissionSetup {
    fn from_stored(value: serde_json::Value) -> Self {
        let flag = |key: &str| {
            value
                .get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        };
        Self {
            asked: flag("asked"),
            resume: flag("resume"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Edge,
}

impl UpdateChannel {
    fn from_stored(value: serde_json::Value) -> Self {
        serde_json::from_value(value).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(skip)]
    pub(crate) ai_key_slot: Option<bool>,
    pub save_folder: PathBuf,
    pub save_layout: SaveLayout,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_export_folder: Option<PathBuf>,
    pub hotkeys: Hotkeys,
    #[serde(flatten)]
    pub preferences: Preferences,
    pub copy_sound: bool,
    pub copy_sound_volume: u8,
    pub editor: EditorPreferences,
    pub show_in_dock: bool,
    pub appearance: Appearance,
    pub recording: RecordingSettings,
    #[serde(default)]
    pub retention: Retention,
    #[serde(default)]
    pub permissions: PermissionSetup,
    #[serde(default)]
    pub agent_access: bool,
    #[serde(default)]
    pub update_channel: UpdateChannel,
    #[serde(skip)]
    pub(crate) scroll_by_hand: bool,
}

impl Settings {
    pub fn defaults(pictures_dir: &Path) -> Self {
        Self {
            ai_key_slot: None,
            save_folder: pictures_dir.join(DEFAULT_FOLDER_NAME),
            save_layout: SaveLayout::default(),
            hotkeys: Hotkeys::default(),
            preferences: Preferences::default(),
            copy_sound: true,
            copy_sound_volume: DEFAULT_COPY_SOUND_VOLUME,
            editor: EditorPreferences::default(),
            show_in_dock: false,
            appearance: Appearance::default(),
            recording: RecordingSettings::default(),
            retention: Retention::default(),
            permissions: PermissionSetup::default(),
            agent_access: false,
            last_export_folder: None,
            update_channel: UpdateChannel::Stable,
            scroll_by_hand: false,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SaveLayout {
    #[serde(default)]
    pub by_month: bool,
    #[serde(default)]
    pub include_app_name: bool,
}

pub const DEFAULT_COPY_SOUND_VOLUME: u8 = 50;

pub fn clamp_copy_sound_volume(percent: u32) -> u8 {
    u8::try_from(percent.min(100)).unwrap_or(100)
}

fn copy_sound_volume(value: &serde_json::Value) -> Option<u8> {
    let percent = value.as_f64().filter(|percent| percent.is_finite())?;
    Some(percent.round().clamp(0.0, 100.0) as u8)
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredSettings {
    ai_key_slot: Option<bool>,
    save_folder: Option<PathBuf>,
    #[serde(default)]
    save_layout: Option<SaveLayout>,
    hotkeys: Option<StoredHotkeys>,
    after_capture: Option<AfterCapture>,
    copy_to_clipboard: Option<bool>,
    #[serde(default)]
    copy_sound: Option<bool>,
    copy_sound_volume: Option<serde_json::Value>,
    ai: Option<AiSettings>,
    #[serde(default)]
    region_toolbar: Option<bool>,
    #[serde(default)]
    toolbar_tick: Option<bool>,
    editor: Option<serde_json::Value>,
    show_in_dock: Option<bool>,
    appearance: Option<serde_json::Value>,
    recording: Option<serde_json::Value>,
    retention: Option<serde_json::Value>,
    permissions: Option<serde_json::Value>,
    agent_access: Option<bool>,
    last_export_folder: Option<PathBuf>,
    update_channel: Option<serde_json::Value>,
    #[serde(default)]
    scroll_by_hand: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct StoredHotkeys {
    #[serde(rename = "allInOne")]
    all_in_one: Option<String>,
    region: Option<String>,
    window: Option<String>,
    screen: Option<String>,
    text: Option<String>,
    colour: Option<String>,
    library: Option<String>,
    steps: Option<String>,
    scroll: Option<String>,
    #[serde(rename = "recordPause")]
    record_pause: Option<String>,
    #[serde(rename = "recordStop")]
    record_stop: Option<String>,
    record: Option<String>,
}

impl StoredHotkeys {
    fn merge_onto(self, defaults: Hotkeys) -> Hotkeys {
        let pick = |stored: Option<String>, default: String| {
            stored
                .filter(|value| !value.trim().is_empty())
                .unwrap_or(default)
        };
        let maybe_empty = |stored: Option<String>, default: String| {
            stored.map_or(default, |value| value.trim().to_owned())
        };
        let fallback = defaults.clone();
        let came_later = [self.record_pause.is_none(), self.record_stop.is_none()];
        let mut stored = Hotkeys {
            all_in_one: pick(self.all_in_one, defaults.all_in_one),
            region: pick(self.region, defaults.region),
            window: pick(self.window, defaults.window),
            screen: pick(self.screen, defaults.screen),
            text: pick(self.text, defaults.text),
            colour: pick(self.colour, defaults.colour),
            library: pick(self.library, defaults.library),
            steps: pick(self.steps, defaults.steps),
            scroll: maybe_empty(self.scroll, defaults.scroll),
            record_pause: maybe_empty(self.record_pause, defaults.record_pause),
            record_stop: maybe_empty(self.record_stop, defaults.record_stop),
            record: maybe_empty(self.record, defaults.record),
        };
        if came_later[0] && stored.repeats(&stored.record_pause) {
            stored.record_pause.clear();
        }
        if came_later[1] && stored.repeats(&stored.record_stop) {
            stored.record_stop.clear();
        }
        stored.without_erase_keys(&fallback)
    }
}

impl StoredSettings {
    fn merge_onto(self, defaults: Settings) -> Settings {
        Settings {
            ai_key_slot: self.ai_key_slot,
            save_folder: self
                .save_folder
                .filter(|folder| !folder.as_os_str().is_empty())
                .unwrap_or(defaults.save_folder),
            save_layout: self.save_layout.unwrap_or(defaults.save_layout),
            hotkeys: match self.hotkeys {
                Some(stored) => stored.merge_onto(defaults.hotkeys),
                None => defaults.hotkeys,
            },
            preferences: Preferences {
                after_capture: self
                    .after_capture
                    .unwrap_or(defaults.preferences.after_capture),
                copy_to_clipboard: self
                    .copy_to_clipboard
                    .unwrap_or(defaults.preferences.copy_to_clipboard),
                ai: self.ai.unwrap_or(defaults.preferences.ai),
                region_toolbar: self
                    .region_toolbar
                    .unwrap_or(defaults.preferences.region_toolbar),
                toolbar_tick: self
                    .toolbar_tick
                    .unwrap_or(defaults.preferences.toolbar_tick),
            },
            copy_sound: self.copy_sound.unwrap_or(defaults.copy_sound),
            copy_sound_volume: self
                .copy_sound_volume
                .as_ref()
                .and_then(copy_sound_volume)
                .unwrap_or(defaults.copy_sound_volume),
            editor: match self.editor {
                Some(stored) => EditorPreferences::from_stored(stored),
                None => defaults.editor,
            },
            show_in_dock: self.show_in_dock.unwrap_or(defaults.show_in_dock),
            appearance: self
                .appearance
                .map(Appearance::from_stored)
                .unwrap_or(defaults.appearance),
            recording: self
                .recording
                .map(RecordingSettings::from_stored)
                .unwrap_or(defaults.recording),
            retention: self
                .retention
                .map(Retention::from_stored)
                .unwrap_or(defaults.retention),
            permissions: self
                .permissions
                .map(PermissionSetup::from_stored)
                .unwrap_or(defaults.permissions),
            agent_access: self.agent_access.unwrap_or(defaults.agent_access),
            last_export_folder: self.last_export_folder,
            update_channel: self
                .update_channel
                .map(UpdateChannel::from_stored)
                .unwrap_or(defaults.update_channel),
            scroll_by_hand: self.scroll_by_hand.unwrap_or(defaults.scroll_by_hand),
        }
    }
}

#[derive(Debug)]
pub enum SettingsError {
    Io(io::Error),
    Parse(serde_json::Error),
    Invalid(String),
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "{err}"),
            Self::Parse(err) => write!(f, "settings file is not valid: {err}"),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for SettingsError {}

impl From<io::Error> for SettingsError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl From<serde_json::Error> for SettingsError {
    fn from(err: serde_json::Error) -> Self {
        Self::Parse(err)
    }
}

pub fn load(path: &Path, defaults: Settings) -> Result<Settings, SettingsError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(defaults),
        Err(err) => return Err(err.into()),
    };
    let stored: StoredSettings = serde_json::from_str(&text)?;
    Ok(stored.merge_onto(defaults))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsOnDisk<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    ai_key_slot: Option<bool>,
    save_folder: &'a Path,
    save_layout: SaveLayout,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_export_folder: Option<&'a Path>,
    hotkeys: &'a Hotkeys,
    after_capture: AfterCapture,
    copy_to_clipboard: bool,
    copy_sound: bool,
    copy_sound_volume: u8,
    ai: AiOnDisk<'a>,
    region_toolbar: bool,
    toolbar_tick: bool,
    editor: &'a EditorPreferences,
    show_in_dock: bool,
    appearance: Appearance,
    recording: &'a RecordingSettings,
    retention: Retention,
    permissions: PermissionSetup,
    agent_access: bool,
    update_channel: UpdateChannel,
    scroll_by_hand: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AiOnDisk<'a> {
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    automatic_descriptions: Option<bool>,
    provider: Option<AiProvider>,
    endpoint: &'a str,
    model: &'a str,
    claude_model: &'a str,
    codex_model: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    api_key: Option<&'a str>,
    new_captures_only: bool,
    tidy_text: bool,
    notice_pending: bool,
}

impl<'a> SettingsOnDisk<'a> {
    fn new(settings: &'a Settings) -> Self {
        let AiSettings {
            enabled,
            automatic_descriptions,
            provider,
            endpoint,
            model,
            claude_model,
            codex_model,
            api_key,
            new_captures_only,
            tidy_text,
            notice_pending,
            api_key_storage,
        } = &settings.preferences.ai;
        Self {
            ai_key_slot: settings.ai_key_slot,
            save_folder: &settings.save_folder,
            save_layout: settings.save_layout,
            hotkeys: &settings.hotkeys,
            after_capture: settings.preferences.after_capture,
            copy_to_clipboard: settings.preferences.copy_to_clipboard,
            copy_sound: settings.copy_sound,
            copy_sound_volume: settings.copy_sound_volume,
            ai: AiOnDisk {
                enabled: *enabled,
                automatic_descriptions: *automatic_descriptions,
                provider: *provider,
                endpoint,
                model,
                claude_model,
                codex_model,
                api_key: match api_key_storage {
                    ApiKeyStorage::Keychain => None,
                    ApiKeyStorage::Locked | ApiKeyStorage::SettingsFile => api_key.as_deref(),
                },
                new_captures_only: *new_captures_only,
                tidy_text: *tidy_text,
                notice_pending: *notice_pending,
            },
            region_toolbar: settings.preferences.region_toolbar,
            toolbar_tick: settings.preferences.toolbar_tick,
            editor: &settings.editor,
            show_in_dock: settings.show_in_dock,
            appearance: settings.appearance,
            recording: &settings.recording,
            retention: settings.retention,
            permissions: settings.permissions,
            agent_access: settings.agent_access,
            last_export_folder: settings.last_export_folder.as_deref(),
            update_channel: settings.update_channel,
            scroll_by_hand: settings.scroll_by_hand,
        }
    }
}

pub fn save(path: &Path, settings: &Settings) -> Result<(), SettingsError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut json = serde_json::to_string_pretty(&SettingsOnDisk::new(settings))?;
    json.push('\n');
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn validate_save_folder(input: &str) -> Result<PathBuf, SettingsError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(SettingsError::Invalid("Choose a save folder.".into()));
    }
    let folder = PathBuf::from(trimmed);
    if !folder.is_absolute() {
        return Err(SettingsError::Invalid(format!(
            "The save folder must be a full path, not `{trimmed}`."
        )));
    }
    Ok(folder)
}

#[derive(Debug)]
pub struct SettingsStore {
    path: PathBuf,
    current: Settings,
    first_run: bool,
    keys: Arc<dyn KeyStore>,
    keychain_worked: bool,
    key_missed_at: Option<Instant>,
}

pub struct UnreadKey {
    keys: Arc<dyn KeyStore>,
    account: String,
}

impl UnreadKey {
    pub fn read(&self) -> Result<Option<String>, KeyStoreError> {
        self.keys.get(&self.account)
    }
}

fn key_account(ai: &AiSettings, slot: Option<bool>) -> String {
    use sha2::{Digest, Sha256};
    match slot {
        None => crate::keychain::ACCOUNT.to_owned(),
        Some(slot) => format!(
            "ai-endpoint-{:x}-{}",
            Sha256::digest(ai.endpoint.trim().trim_end_matches('/').as_bytes()),
            u8::from(slot)
        ),
    }
}

impl SettingsStore {
    pub fn open(path: PathBuf, defaults: Settings) -> Self {
        Self::open_with_keys(path, defaults, Box::new(OsKeyStore))
    }

    pub fn open_with_keys(path: PathBuf, defaults: Settings, keys: Box<dyn KeyStore>) -> Self {
        let first_run = !path.exists();
        let current = load(&path, defaults.clone()).unwrap_or_else(|err| {
            eprintln!(
                "Grab-it: using default settings, could not read {}: {err}",
                path.display()
            );
            defaults
        });
        let mut store = Self {
            path,
            current,
            first_run,
            keys: Arc::from(keys),
            keychain_worked: false,
            key_missed_at: None,
        };
        store.load_api_key();
        store
    }

    fn load_api_key(&mut self) {
        let account = key_account(&self.current.preferences.ai, self.current.ai_key_slot);
        let stored = match self.keys.get(&account) {
            Ok(stored) => {
                self.keychain_worked = true;
                stored
            }
            Err(err) => {
                eprintln!("Grab-it: could not read the API key from the keychain: {err}");
                let ai = &mut self.current.preferences.ai;
                let in_file = ai
                    .api_key
                    .as_deref()
                    .is_some_and(|key| !key.trim().is_empty());
                ai.api_key_storage = if err.locked && !in_file {
                    ApiKeyStorage::Locked
                } else {
                    ApiKeyStorage::SettingsFile
                };
                self.key_missed_at = (!in_file).then(Instant::now);
                return;
            }
        };
        let in_file = self
            .current
            .preferences
            .ai
            .api_key
            .clone()
            .filter(|key| !key.trim().is_empty());
        let Some(key) = in_file else {
            self.current.preferences.ai.api_key = stored;
            self.current.preferences.ai.api_key_storage = ApiKeyStorage::Keychain;
            return;
        };
        if stored.as_deref() != Some(key.as_str())
            && let Err(err) = self.keys.set(&account, &key)
        {
            eprintln!("Grab-it: keeping the API key in settings.json, could not move it: {err}");
            self.current.preferences.ai.api_key_storage = ApiKeyStorage::SettingsFile;
            return;
        }
        self.current.preferences.ai.api_key_storage = ApiKeyStorage::Keychain;
        if let Err(err) = save(&self.path, &self.current) {
            eprintln!("Grab-it: could not remove the API key from settings.json: {err}");
        }
    }

    pub fn unread_key(&self, after: Duration) -> Option<UnreadKey> {
        self.key_missed_at
            .filter(|missed| missed.elapsed() >= after)
            .map(|_| UnreadKey {
                keys: self.keys.clone(),
                account: key_account(&self.current.preferences.ai, self.current.ai_key_slot),
            })
    }

    pub fn key_read(
        &mut self,
        unread: &UnreadKey,
        read: Result<Option<String>, KeyStoreError>,
    ) -> bool {
        let account = key_account(&self.current.preferences.ai, self.current.ai_key_slot);
        if self.key_missed_at.is_none() || account != unread.account {
            return false;
        }
        match read {
            Ok(key) => {
                self.keychain_worked = true;
                self.key_missed_at = None;
                self.current.preferences.ai.api_key = key;
                self.current.preferences.ai.api_key_storage = ApiKeyStorage::Keychain;
                true
            }
            Err(err) => {
                self.key_missed_at = Some(Instant::now());
                if err.locked {
                    self.current.preferences.ai.api_key_storage = ApiKeyStorage::Locked;
                }
                false
            }
        }
    }

    pub fn is_first_run(&self) -> bool {
        self.first_run
    }

    pub fn finish_first_run(&mut self) -> Result<(), SettingsError> {
        if self.first_run {
            let mut next = self.current.clone();
            next.preferences.ai.notice_pending = true;
            save(&self.path, &next)?;
            self.current = next;
            self.first_run = false;
        }
        Ok(())
    }

    pub fn get(&self) -> &Settings {
        &self.current
    }

    pub fn set_save_folder(&mut self, input: &str) -> Result<Settings, SettingsError> {
        let folder = validate_save_folder(input)?;
        fs::create_dir_all(&folder)?;
        let next = Settings {
            save_folder: folder,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_save_layout(&mut self, layout: SaveLayout) -> Result<Settings, SettingsError> {
        let next = Settings {
            save_layout: layout,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_copy_sound(&mut self, enabled: bool) -> Result<Settings, SettingsError> {
        let next = Settings {
            copy_sound: enabled,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_copy_sound_volume(&mut self, percent: u32) -> Result<Settings, SettingsError> {
        let next = Settings {
            copy_sound_volume: clamp_copy_sound_volume(percent),
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_preferences(
        &mut self,
        update: impl Into<PreferencesUpdate>,
    ) -> Result<Settings, SettingsError> {
        let mut preferences = update.into().apply_to(&self.current.preferences);
        preferences.ai = preferences.ai.validated()?;
        preferences.ai.notice_pending = self.current.preferences.ai.notice_pending
            && (!preferences.ai.enabled || self.current.preferences.ai.enabled);
        let previous = &self.current.preferences.ai;
        let destination_changed =
            previous.endpoint.trim().trim_end_matches('/') != preferences.ai.endpoint;
        let key_changed = previous.api_key != preferences.ai.api_key || destination_changed;
        preferences.ai.api_key_storage = previous.api_key_storage;
        let mut next = Settings {
            preferences,
            ..self.current.clone()
        };
        if key_changed {
            let old_account = key_account(previous, self.current.ai_key_slot);
            next.ai_key_slot = Some(!self.current.ai_key_slot.unwrap_or(false));
            let ai = &mut next.preferences.ai;
            let new_account = key_account(ai, next.ai_key_slot);
            match ai.api_key.as_deref() {
                Some(key) => {
                    if self.keys.set(&new_account, key).is_ok() {
                        ai.api_key_storage = ApiKeyStorage::Keychain;
                    } else {
                        ai.api_key_storage = ApiKeyStorage::SettingsFile;
                        if !destination_changed {
                            next.ai_key_slot = self.current.ai_key_slot;
                        }
                    }
                }
                None => {
                    for account in [&old_account, &new_account] {
                        if let Err(err) = self.keys.delete(account)
                            && self.keychain_worked
                        {
                            return Err(SettingsError::Invalid(format!(
                                "Could not remove the API key from the keychain: {err}"
                            )));
                        }
                    }
                }
            }
            if let Err(err) = save(&self.path, &next) {
                let _ = self.keys.delete(&new_account);
                return Err(err);
            }
            if key_account(&next.preferences.ai, next.ai_key_slot) != old_account {
                let _ = self.keys.delete(&old_account);
            }
            self.key_missed_at = None;
        } else {
            save(&self.path, &next)?;
        }
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn dismiss_ai_notice(&mut self) -> Result<Settings, SettingsError> {
        if self.current.preferences.ai.notice_pending {
            let mut next = self.current.clone();
            next.preferences.ai.notice_pending = false;
            save(&self.path, &next)?;
            self.current = next;
        }
        Ok(self.current.clone())
    }

    pub fn set_editor_preferences(
        &mut self,
        before: &EditorPreferences,
        now: EditorPreferences,
    ) -> Result<EditorPreferences, SettingsError> {
        let next = Settings {
            editor: self.current.editor.with_changes(before, now),
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.editor.clone())
    }

    pub fn set_editor_window_size(&mut self, size: (u32, u32)) -> Result<(), SettingsError> {
        if self.current.editor.window_size == Some(size) {
            return Ok(());
        }
        let next = Settings {
            editor: EditorPreferences {
                window_size: Some(size),
                ..self.current.editor.clone()
            },
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(())
    }

    pub fn set_backdrop_presets(
        &mut self,
        presets: Vec<BackdropPreset>,
    ) -> Result<Vec<BackdropPreset>, SettingsError> {
        let next = Settings {
            editor: EditorPreferences {
                backdrop_presets: BackdropPreset::keep(presets),
                ..self.current.editor.clone()
            },
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.editor.backdrop_presets.clone())
    }

    pub fn set_favorite_colors(
        &mut self,
        colors: Vec<String>,
    ) -> Result<Vec<String>, SettingsError> {
        let next = Settings {
            editor: EditorPreferences {
                favorite_colors: keep_favorite_colors(colors.iter().map(String::as_str)),
                ..self.current.editor.clone()
            },
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.editor.favorite_colors.clone())
    }

    pub fn set_auto_backdrop(&mut self, enabled: bool) -> Result<Settings, SettingsError> {
        let next = Settings {
            editor: EditorPreferences {
                auto_backdrop: Some(enabled),
                ..self.current.editor.clone()
            },
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_show_pointer(&mut self, enabled: bool) -> Result<Settings, SettingsError> {
        let next = Settings {
            editor: EditorPreferences {
                show_pointer: Some(enabled),
                ..self.current.editor.clone()
            },
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_appearance(&mut self, appearance: Appearance) -> Result<Settings, SettingsError> {
        let next = Settings {
            appearance: Appearance {
                text_scale: clamp_text_scale(appearance.text_scale),
                hub_scale: clamp_text_scale(appearance.hub_scale),
                popup_seconds: appearance.popup_seconds.min(MAX_POPUP_SECONDS),
                ..appearance
            },
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_recording(
        &mut self,
        recording: RecordingSettings,
    ) -> Result<Settings, SettingsError> {
        if !RECORDING_FPS.contains(&recording.fps) {
            return Err(SettingsError::Invalid(format!(
                "recordings can be 30 or 60 fps, not {}",
                recording.fps
            )));
        }
        if !RECORDING_COUNTDOWNS.contains(&recording.countdown) {
            return Err(SettingsError::Invalid(format!(
                "a recording can count down 0, 3, 5 or 10 seconds, not {}",
                recording.countdown
            )));
        }
        if !is_hex_color(&recording.webcam_background_color) {
            return Err(SettingsError::Invalid(format!(
                "a webcam background colour is #rrggbb, not {:?}",
                recording.webcam_background_color
            )));
        }
        if !(1..=MAX_WEBCAM_BLUR).contains(&recording.webcam_blur) {
            return Err(SettingsError::Invalid(format!(
                "a webcam background is blurred 1 to {MAX_WEBCAM_BLUR}%, not {}",
                recording.webcam_blur
            )));
        }
        let next = Settings {
            recording: RecordingSettings {
                microphone: recording.microphone.filter(|name| !name.is_empty()),
                camera: recording.camera.filter(|id| !id.is_empty()),
                webcam_background_color: recording.webcam_background_color.to_ascii_lowercase(),
                ..recording
            },
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_retention(&mut self, retention: Retention) -> Result<Settings, SettingsError> {
        if [retention.image, retention.gif, retention.video].contains(&Some(0)) {
            return Err(SettingsError::Invalid(
                "items are kept for at least a day".into(),
            ));
        }
        let next = Settings {
            retention,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_show_in_dock(&mut self, enabled: bool) -> Result<Settings, SettingsError> {
        let next = Settings {
            show_in_dock: enabled,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_scroll_by_hand(&mut self, by_hand: bool) -> Result<Settings, SettingsError> {
        let next = Settings {
            scroll_by_hand: by_hand,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_last_export_folder(&mut self, folder: PathBuf) -> Result<Settings, SettingsError> {
        let next = Settings {
            last_export_folder: Some(folder),
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_agent_access(&mut self, enabled: bool) -> Result<Settings, SettingsError> {
        let next = Settings {
            agent_access: enabled,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_update_channel(
        &mut self,
        channel: UpdateChannel,
    ) -> Result<Settings, SettingsError> {
        let next = Settings {
            update_channel: channel,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_permission_setup(
        &mut self,
        permissions: PermissionSetup,
    ) -> Result<Settings, SettingsError> {
        if self.current.permissions == permissions {
            return Ok(self.current.clone());
        }
        let next = Settings {
            permissions,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }

    pub fn set_hotkeys(&mut self, hotkeys: &Hotkeys) -> Result<Settings, SettingsError> {
        let hotkeys = hotkeys.validated().map_err(SettingsError::Invalid)?;
        hotkeys
            .refuse_new_typing_keys(&self.current.hotkeys)
            .map_err(SettingsError::Invalid)?;
        let next = Settings {
            hotkeys,
            ..self.current.clone()
        };
        save(&self.path, &next)?;
        self.current = next;
        Ok(self.current.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keychain::MemoryKeyStore;
    use tempfile::TempDir;

    fn open_store(path: PathBuf, defaults: Settings) -> SettingsStore {
        SettingsStore::open_with_keys(path, defaults, Box::new(MemoryKeyStore::unavailable()))
    }

    fn ai_on_disk(path: &Path) -> serde_json::Value {
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        json["ai"].clone()
    }

    fn with_key(api_key: Option<&str>) -> Preferences {
        Preferences {
            ai: AiSettings {
                enabled: true,
                provider: Some(AiProvider::Endpoint),
                endpoint: "https://api.openai.com/v1".into(),
                model: "gpt-5-mini".into(),
                api_key: api_key.map(str::to_owned),
                ..AiSettings::default()
            },
            ..Preferences::default()
        }
    }

    fn defaults(dir: &TempDir) -> Settings {
        Settings::defaults(&dir.path().join("Pictures"))
    }

    fn settings_path(dir: &TempDir) -> PathBuf {
        dir.path().join("data").join(SETTINGS_FILE)
    }

    #[test]
    fn default_save_folder_is_grab_it_in_pictures() {
        let settings = Settings::defaults(Path::new("/home/me/Pictures"));
        assert_eq!(
            settings.save_folder,
            PathBuf::from("/home/me/Pictures/Grab-it")
        );
    }

    #[test]
    fn missing_file_loads_defaults() {
        let dir = TempDir::new().unwrap();
        let loaded = load(&settings_path(&dir), defaults(&dir)).unwrap();
        assert_eq!(loaded, defaults(&dir));
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let settings = Settings {
            ai_key_slot: None,
            save_folder: dir.path().join("Shots"),
            save_layout: SaveLayout {
                by_month: true,
                include_app_name: false,
            },
            hotkeys: Hotkeys {
                region: "Ctrl+Shift+R".into(),
                ..Hotkeys::default()
            },
            preferences: Preferences {
                after_capture: AfterCapture::Nothing,
                copy_to_clipboard: false,
                ai: AiSettings {
                    enabled: true,
                    model: "llava".into(),
                    api_key: Some("sk-test".into()),
                    ..AiSettings::default()
                },
                region_toolbar: true,
                toolbar_tick: true,
            },
            copy_sound: false,
            copy_sound_volume: 30,
            editor: EditorPreferences {
                color: Some("#0090ff".into()),
                ..EditorPreferences::default()
            },
            show_in_dock: true,
            appearance: Appearance::default(),
            recording: RecordingSettings {
                format: RecordingFormat::Gif,
                quality: RecordingQuality::Low,
                size: RecordingSize::Full,
                fps: 60,
                show_cursor: false,
                show_clicks: true,
                show_keystrokes: true,
                audio: RecordingAudio::Microphone,
                microphone: Some("USB Microphone".into()),
                remove_noise: true,
                show_webcam: true,
                camera: Some("3f9a1c".into()),
                webcam_shape: WebcamShape::Arch,
                mirror_webcam: false,
                webcam_background: WebcamBackground::Color,
                webcam_background_color: "#336699".into(),
                webcam_blur: 80,
                countdown: 5,
                source: RecordingSource::Screen,
            },
            retention: Retention {
                image: None,
                gif: Some(90),
                video: Some(30),
                removal: Removal::Permanent,
            },
            permissions: PermissionSetup {
                asked: true,
                resume: true,
            },
            agent_access: true,
            last_export_folder: Some(dir.path().join("exports")),
            update_channel: UpdateChannel::Edge,
            scroll_by_hand: true,
        };
        save(&path, &settings).unwrap();
        assert_eq!(load(&path, defaults(&dir)).unwrap(), settings);
    }

    #[test]
    fn older_settings_have_no_export_folder() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join(SETTINGS_FILE);
        fs::write(&path, r#"{"showInDock": true}"#).unwrap();
        let settings = load(&path, defaults(&dir)).unwrap();
        assert!(settings.show_in_dock);
        assert!(settings.last_export_folder.is_none());
        save(&path, &settings).unwrap();
        assert!(
            !fs::read_to_string(path)
                .unwrap()
                .contains("lastExportFolder")
        );
    }

    #[test]
    fn store_remembers_the_export_folder_between_sessions() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        let folder = dir.path().join("exports");
        let updated = store.set_last_export_folder(folder.clone()).unwrap();
        assert_eq!(updated.last_export_folder.as_ref(), Some(&folder));
        let reopened = open_store(path, defaults(&dir));
        assert_eq!(reopened.get().last_export_folder.as_ref(), Some(&folder));
    }

    #[test]
    fn who_scrolls_is_grab_it_by_default_and_remembered() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        assert!(!store.get().scroll_by_hand);
        assert!(store.set_scroll_by_hand(true).unwrap().scroll_by_hand);
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("\"scrollByHand\": true")
        );
        let reopened = open_store(path, defaults(&dir));
        assert!(reopened.get().scroll_by_hand);
    }

    #[test]
    fn a_hotkey_saved_as_an_erase_key_is_cleared_and_the_rest_still_loads() {
        let dir = TempDir::new().unwrap();
        let load_hotkeys = |hotkeys: serde_json::Value| {
            let path = settings_path(&dir);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let stored = serde_json::json!({ "hotkeys": hotkeys, "copyToClipboard": false });
            fs::write(&path, stored.to_string()).unwrap();
            let settings = load(&path, defaults(&dir)).unwrap();
            assert!(!settings.preferences.copy_to_clipboard);
            settings.hotkeys
        };
        let hotkeys = load_hotkeys(serde_json::json!({
            "scroll": "Backspace",
            "window": "Delete",
            "region": "Ctrl+Backspace",
            "screen": "S",
        }));
        assert_eq!(hotkeys.scroll, "");
        assert_eq!(hotkeys.window, Hotkeys::default().window);
        assert_eq!(hotkeys.region, "Ctrl+Backspace");
        assert_eq!(hotkeys.screen, "S");

        let taken = load_hotkeys(serde_json::json!({
            "window": "Backspace",
            "region": Hotkeys::default().window,
        }));
        assert_eq!(taken.region, Hotkeys::default().window);
        assert_eq!(taken.window, "Backspace");
    }

    #[test]
    fn agent_access_is_off_by_default_and_remembered() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        assert!(!defaults(&dir).agent_access);
        let mut store = SettingsStore::open(path.clone(), defaults(&dir));
        assert!(!store.get().agent_access);
        assert!(store.set_agent_access(true).unwrap().agent_access);
        assert!(load(&path, defaults(&dir)).unwrap().agent_access);
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["agentAccess"], true);
        fs::write(&path, r#"{"showInDock": false}"#).unwrap();
        assert!(!load(&path, defaults(&dir)).unwrap().agent_access);
    }

    #[test]
    fn update_channel_is_stable_by_default_and_remembered() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        assert_eq!(defaults(&dir).update_channel, UpdateChannel::Stable);
        let mut store = SettingsStore::open(path.clone(), defaults(&dir));
        assert_eq!(store.get().update_channel, UpdateChannel::Stable);
        assert_eq!(
            store
                .set_update_channel(UpdateChannel::Edge)
                .unwrap()
                .update_channel,
            UpdateChannel::Edge
        );
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().update_channel,
            UpdateChannel::Edge
        );
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["updateChannel"], "edge");
        fs::write(&path, r#"{"showInDock": true}"#).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.update_channel, UpdateChannel::Stable);
        assert!(loaded.show_in_dock);
        fs::write(&path, r#"{"showInDock": true, "updateChannel": "nightly"}"#).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.update_channel, UpdateChannel::Stable);
        assert!(loaded.show_in_dock);
    }

    #[test]
    fn dock_icon_is_off_by_default_and_remembered() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        assert!(!defaults(&dir).show_in_dock);
        assert!(!load(&path, defaults(&dir)).unwrap().show_in_dock);
        let mut store = SettingsStore::open(path.clone(), defaults(&dir));
        assert!(store.set_show_in_dock(true).unwrap().show_in_dock);
        assert!(load(&path, defaults(&dir)).unwrap().show_in_dock);
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["showInDock"], true);
        assert!(!store.set_show_in_dock(false).unwrap().show_in_dock);
        assert!(!load(&path, defaults(&dir)).unwrap().show_in_dock);
    }

    #[test]
    fn an_existing_install_keeps_its_dock_icon() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"showInDock": true}"#).unwrap();
        assert!(load(&path, defaults(&dir)).unwrap().show_in_dock);
        fs::write(&path, r#"{"copySound": true}"#).unwrap();
        assert!(!load(&path, defaults(&dir)).unwrap().show_in_dock);
    }

    #[test]
    fn appearance_is_saved_capped_and_read_leniently() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        assert_eq!(store.get().appearance, Appearance::default());
        let saved = store
            .set_appearance(Appearance {
                text_scale: 400,
                hub_scale: 50,
                popup_corner: PopupCorner::TopRight,
                popup_seconds: 500,
            })
            .unwrap()
            .appearance;
        assert_eq!(saved.popup_seconds, MAX_POPUP_SECONDS);
        assert_eq!(saved.text_scale, MAX_TEXT_SCALE);
        assert_eq!(saved.hub_scale, MIN_TEXT_SCALE);
        assert_eq!(Appearance::default().zoom(), 1.1);
        assert_eq!(load(&path, defaults(&dir)).unwrap().appearance, saved);
        assert_eq!(
            serde_json::to_value(saved).unwrap(),
            serde_json::json!({"textScale": 130, "hubScale": 85, "popupCorner": "topRight", "popupSeconds": 60})
        );

        fs::write(
            &path,
            r#"{"appearance": {"textScale": "huge", "popupCorner": "topLeft", "popupSeconds": -3}}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().appearance;
        assert_eq!(loaded.text_scale, DEFAULT_TEXT_SCALE);
        assert_eq!(loaded.popup_corner, PopupCorner::TopLeft);
        assert_eq!(loaded.popup_seconds, 8);
    }

    #[test]
    fn text_size_steps_by_the_slider_step_within_its_range() {
        let at = |text_scale| Appearance {
            text_scale,
            ..Appearance::default()
        };
        let step = |text_scale, step| at(text_scale).stepped(step).text_scale;
        assert_eq!(step(110, TextSizeStep::Bigger), 115);
        assert_eq!(step(110, TextSizeStep::Smaller), 105);
        assert_eq!(step(MAX_TEXT_SCALE, TextSizeStep::Bigger), MAX_TEXT_SCALE);
        assert_eq!(step(MIN_TEXT_SCALE, TextSizeStep::Smaller), MIN_TEXT_SCALE);
        assert_eq!(
            step(MIN_TEXT_SCALE, TextSizeStep::Reset),
            DEFAULT_TEXT_SCALE
        );
        assert_eq!(step(112, TextSizeStep::Bigger), 115);
        assert_eq!(step(112, TextSizeStep::Smaller), 110);
        let hub = Appearance {
            hub_scale: 90,
            popup_seconds: 3,
            ..Appearance::default()
        };
        assert_eq!(
            hub.stepped(TextSizeStep::Bigger),
            Appearance {
                text_scale: 115,
                ..hub
            }
        );
    }

    #[test]
    fn recordings_default_to_high_quality_mp4() {
        let dir = TempDir::new().unwrap();
        let recording = defaults(&dir).recording;
        assert_eq!(recording.format, RecordingFormat::Mp4);
        assert_eq!(recording.quality, RecordingQuality::High);
        assert_eq!(RecordingFormat::Mp4.extension(), "mp4");
        assert_eq!(RecordingFormat::Gif.extension(), "gif");
        assert_eq!(RecordingQuality::Low.bits_per_pixel(), 0.05);
        assert_eq!(RecordingQuality::Medium.bits_per_pixel(), 0.1);
        assert_eq!(RecordingQuality::High.bits_per_pixel(), 0.2);
        assert_eq!(
            serde_json::to_value(recording).unwrap(),
            serde_json::json!({
                "format": "mp4",
                "quality": "high",
                "fps": 30,
                "showCursor": true,
                "showClicks": false,
                "showKeystrokes": false,
                "audio": "none",
                "microphone": null,
                "removeNoise": false,
                "showWebcam": false,
                "camera": null,
                "webcamShape": "squircle",
                "mirrorWebcam": true,
                "webcamBackground": "none",
                "webcamBackgroundColor": "#202124",
                "webcamBlur": 50,
                "countdown": 0,
                "size": "standard",
                "source": "region",
            })
        );
    }

    #[test]
    fn recordings_are_silent_by_default_and_remember_the_microphone() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let recording = defaults(&dir).recording;
        assert_eq!(recording.audio, RecordingAudio::None);
        assert_eq!(recording.microphone, None);

        let mut store = open_store(path.clone(), defaults(&dir));
        let chosen = RecordingSettings {
            audio: RecordingAudio::Microphone,
            microphone: Some("alsa_input.usb-Blue_Yeti-00.analog-stereo".into()),
            ..RecordingSettings::default()
        };
        assert_eq!(
            store.set_recording(chosen.clone()).unwrap().recording,
            chosen
        );
        assert_eq!(load(&path, defaults(&dir)).unwrap().recording, chosen);

        let blank = RecordingSettings {
            microphone: Some(String::new()),
            ..chosen.clone()
        };
        assert_eq!(
            store.set_recording(blank).unwrap().recording.microphone,
            None
        );

        fs::write(
            &path,
            r#"{"recording": {"audio": "speakers", "microphone": 7}}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().recording;
        assert_eq!(loaded.audio, RecordingAudio::None);
        assert_eq!(loaded.microphone, None);
        fs::write(
            &path,
            r#"{"recording": {"audio": "microphone", "microphone": "Mic"}}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().recording;
        assert_eq!(loaded.audio, RecordingAudio::Microphone);
        assert_eq!(loaded.microphone.as_deref(), Some("Mic"));
    }

    #[test]
    fn system_sound_is_recorded_alone_or_with_the_microphone() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        for (stored, audio) in [
            ("system", RecordingAudio::System),
            ("both", RecordingAudio::Both),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(
                &path,
                format!(r#"{{"recording": {{"audio": "{stored}"}}}}"#),
            )
            .unwrap();
            assert_eq!(load(&path, defaults(&dir)).unwrap().recording.audio, audio);
            assert_eq!(serde_json::to_value(audio).unwrap(), stored);
        }
        let records = |audio: RecordingAudio| (audio.microphone(), audio.system());
        assert_eq!(records(RecordingAudio::None), (false, false));
        assert_eq!(records(RecordingAudio::Microphone), (true, false));
        assert_eq!(records(RecordingAudio::System), (false, true));
        assert_eq!(records(RecordingAudio::Both), (true, true));
    }

    #[test]
    fn recording_is_saved_and_read_leniently() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"showInDock": true}"#).unwrap();
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().recording,
            RecordingSettings::default()
        );

        let mut store = open_store(path.clone(), defaults(&dir));
        let chosen = RecordingSettings {
            format: RecordingFormat::Gif,
            quality: RecordingQuality::Medium,
            fps: 60,
            show_cursor: false,
            show_clicks: true,
            ..RecordingSettings::default()
        };
        assert_eq!(
            store.set_recording(chosen.clone()).unwrap().recording,
            chosen
        );
        assert_eq!(load(&path, defaults(&dir)).unwrap().recording, chosen);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            json["recording"],
            serde_json::json!({
                "format": "gif",
                "quality": "medium",
                "fps": 60,
                "showCursor": false,
                "showClicks": true,
                "showKeystrokes": false,
                "audio": "none",
                "microphone": null,
                "removeNoise": false,
                "showWebcam": false,
                "camera": null,
                "webcamShape": "squircle",
                "mirrorWebcam": true,
                "webcamBackground": "none",
                "webcamBackgroundColor": "#202124",
                "webcamBlur": 50,
                "countdown": 0,
                "size": "standard",
                "source": "region",
            })
        );
        assert_eq!(json["showInDock"], true);

        fs::write(
            &path,
            r#"{"recording": {"format": "webm", "quality": "low"}}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().recording;
        assert_eq!(loaded.format, RecordingFormat::Mp4);
        assert_eq!(loaded.quality, RecordingQuality::Low);
        assert_eq!(loaded.fps, 30);
        assert!(loaded.show_cursor);
        assert!(!loaded.show_clicks);
        assert!(!loaded.show_keystrokes);
    }

    #[test]
    fn webcam_is_off_by_default_and_remembered() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let recording = defaults(&dir).recording;
        assert!(!recording.show_webcam);
        assert_eq!(recording.camera, None);
        assert_eq!(recording.webcam_shape, WebcamShape::Squircle);
        assert!(recording.mirror_webcam);
        for (shape, name) in [
            (WebcamShape::Squircle, "squircle"),
            (WebcamShape::Round, "round"),
            (WebcamShape::Arch, "arch"),
            (WebcamShape::Pill, "pill"),
            (WebcamShape::Wide, "wide"),
            (WebcamShape::Blob, "blob"),
        ] {
            assert_eq!(shape.as_str(), name);
            assert_eq!(serde_json::to_value(shape).unwrap(), name);
        }

        let mut store = open_store(path.clone(), defaults(&dir));
        let chosen = RecordingSettings {
            show_webcam: true,
            camera: Some("c0ffee".into()),
            webcam_shape: WebcamShape::Pill,
            mirror_webcam: false,
            ..RecordingSettings::default()
        };
        assert_eq!(
            store.set_recording(chosen.clone()).unwrap().recording,
            chosen
        );
        assert_eq!(load(&path, defaults(&dir)).unwrap().recording, chosen);

        let blank = RecordingSettings {
            camera: Some(String::new()),
            ..chosen
        };
        assert_eq!(store.set_recording(blank).unwrap().recording.camera, None);

        fs::write(
            &path,
            r#"{"recording": {"showWebcam": "yes", "camera": 3, "webcamShape": "star", "mirrorWebcam": "no"}}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().recording;
        assert!(!loaded.show_webcam);
        assert_eq!(loaded.camera, None);
        assert_eq!(loaded.webcam_shape, WebcamShape::Squircle);
        assert!(loaded.mirror_webcam);
        fs::write(
            &path,
            r#"{"recording": {"showWebcam": true, "camera": "cam", "webcamShape": "rounded", "mirrorWebcam": false}}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().recording;
        assert!(loaded.show_webcam);
        assert_eq!(loaded.camera.as_deref(), Some("cam"));
        assert_eq!(loaded.webcam_shape, WebcamShape::Squircle);
        assert!(!loaded.mirror_webcam);
    }

    #[test]
    fn the_webcam_background_is_off_by_default_and_remembered() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let recording = defaults(&dir).recording;
        assert_eq!(recording.webcam_background, WebcamBackground::None);
        assert_eq!(recording.webcam_background_color, "#202124");
        assert_eq!(recording.webcam_blur, 50);
        for (background, name) in [
            (WebcamBackground::None, "none"),
            (WebcamBackground::Blur, "blur"),
            (WebcamBackground::Color, "color"),
        ] {
            assert_eq!(background.as_str(), name);
            assert_eq!(serde_json::to_value(background).unwrap(), name);
        }

        let mut store = open_store(path.clone(), defaults(&dir));
        let chosen = RecordingSettings {
            webcam_background: WebcamBackground::Blur,
            webcam_background_color: "#0a0B0c".into(),
            webcam_blur: 100,
            ..RecordingSettings::default()
        };
        let saved = store.set_recording(chosen.clone()).unwrap().recording;
        assert_eq!(saved.webcam_background, WebcamBackground::Blur);
        assert_eq!(saved.webcam_background_color, "#0a0b0c");
        assert_eq!(saved.webcam_blur, 100);
        assert_eq!(load(&path, defaults(&dir)).unwrap().recording, saved);

        for bad in [
            RecordingSettings {
                webcam_background_color: "red".into(),
                ..chosen.clone()
            },
            RecordingSettings {
                webcam_background_color: "#12345".into(),
                ..chosen.clone()
            },
            RecordingSettings {
                webcam_blur: 0,
                ..chosen.clone()
            },
            RecordingSettings {
                webcam_blur: 101,
                ..chosen.clone()
            },
        ] {
            assert!(store.set_recording(bad).is_err());
        }
        assert_eq!(load(&path, defaults(&dir)).unwrap().recording, saved);

        fs::write(
            &path,
            r#"{"recording": {"webcamBackground": "image", "webcamBackgroundColor": "blue", "webcamBlur": 0}}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().recording;
        assert_eq!(loaded.webcam_background, WebcamBackground::None);
        assert_eq!(loaded.webcam_background_color, "#202124");
        assert_eq!(loaded.webcam_blur, 50);
        fs::write(
            &path,
            r##"{"recording": {"webcamBackground": "color", "webcamBackgroundColor": "#FFAA00", "webcamBlur": 300}}"##,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().recording;
        assert_eq!(loaded.webcam_background, WebcamBackground::Color);
        assert_eq!(loaded.webcam_background_color, "#ffaa00");
        assert_eq!(loaded.webcam_blur, 50);
    }

    #[test]
    fn a_countdown_is_off_by_default_and_one_of_the_offered_lengths() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        assert_eq!(defaults(&dir).recording.countdown, 0);
        let mut store = open_store(path.clone(), defaults(&dir));
        let three = RecordingSettings {
            countdown: 3,
            ..RecordingSettings::default()
        };
        assert_eq!(store.set_recording(three).unwrap().recording.countdown, 3);
        assert_eq!(load(&path, defaults(&dir)).unwrap().recording.countdown, 3);
        let odd = RecordingSettings {
            countdown: 7,
            ..RecordingSettings::default()
        };
        assert!(store.set_recording(odd).is_err());
        fs::write(&path, r#"{"recording": {"countdown": 4}}"#).unwrap();
        assert_eq!(load(&path, defaults(&dir)).unwrap().recording.countdown, 0);
    }

    #[test]
    fn the_record_source_starts_on_region_and_remembers_the_last_one() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        assert_eq!(defaults(&dir).recording.source, RecordingSource::Region);
        let mut store = open_store(path.clone(), defaults(&dir));
        let window = RecordingSettings {
            source: RecordingSource::Window,
            ..RecordingSettings::default()
        };
        assert_eq!(
            store.set_recording(window).unwrap().recording.source,
            RecordingSource::Window
        );
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().recording.source,
            RecordingSource::Window
        );
        fs::write(&path, r#"{"recording": {"source": "screen"}}"#).unwrap();
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().recording.source,
            RecordingSource::Screen
        );
        fs::write(&path, r#"{"recording": {"source": "tab"}}"#).unwrap();
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().recording.source,
            RecordingSource::Region
        );
    }

    #[test]
    fn recording_frame_rate_is_30_or_60() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"recording": {"fps": 24, "showCursor": "no"}}"#).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().recording;
        assert_eq!(loaded.fps, 30);
        assert!(loaded.show_cursor);
        fs::write(&path, r#"{"recording": {"fps": 60}}"#).unwrap();
        assert_eq!(load(&path, defaults(&dir)).unwrap().recording.fps, 60);

        let mut store = open_store(path.clone(), defaults(&dir));
        let odd = RecordingSettings {
            fps: 25,
            ..RecordingSettings::default()
        };
        assert!(store.set_recording(odd).is_err());
        assert_eq!(load(&path, defaults(&dir)).unwrap().recording.fps, 60);
    }

    #[test]
    fn retention_keeps_everything_forever_in_the_trash_by_default() {
        let dir = TempDir::new().unwrap();
        let retention = defaults(&dir).retention;
        assert_eq!(
            retention,
            Retention {
                image: None,
                gif: None,
                video: None,
                removal: Removal::Trash,
            }
        );
    }

    #[test]
    fn an_older_settings_file_without_retention_keeps_everything() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"showInDock": true, "recording": {"fps": 60}}"#).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.retention, Retention::default());
        assert!(loaded.show_in_dock);
    }

    #[test]
    fn the_copy_sound_is_on_at_half_volume_by_default() {
        let dir = TempDir::new().unwrap();
        let fresh = load(&settings_path(&dir), defaults(&dir)).unwrap();
        assert!(fresh.copy_sound);
        assert_eq!(fresh.copy_sound_volume, DEFAULT_COPY_SOUND_VOLUME);
        assert_eq!(DEFAULT_COPY_SOUND_VOLUME, 50);

        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"showInDock": false}"#).unwrap();
        let older = load(&path, defaults(&dir)).unwrap();
        assert!(older.copy_sound);
        assert_eq!(older.copy_sound_volume, 50);
    }

    #[test]
    fn a_saved_off_copy_sound_stays_off() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"copySound": false}"#).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert!(!loaded.copy_sound);
        assert_eq!(loaded.copy_sound_volume, 50);
        save(&path, &loaded).unwrap();
        let reloaded = load(&path, defaults(&dir)).unwrap();
        assert!(!reloaded.copy_sound);
    }

    #[test]
    fn the_copy_sound_volume_is_read_leniently_and_clamped() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for (stored, expected) in [
            ("0", 0),
            ("35", 35),
            ("100", 100),
            ("250", 100),
            ("-4", 0),
            ("42.6", 43),
            (r#""loud""#, 50),
            ("null", 50),
        ] {
            fs::write(&path, format!(r#"{{"copySoundVolume": {stored}}}"#)).unwrap();
            let loaded = load(&path, defaults(&dir)).unwrap();
            assert_eq!(loaded.copy_sound_volume, expected, "stored {stored}");
        }
    }

    #[test]
    fn set_copy_sound_volume_clamps_and_persists() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        assert_eq!(
            store.set_copy_sound_volume(35).unwrap().copy_sound_volume,
            35
        );
        assert_eq!(load(&path, defaults(&dir)).unwrap().copy_sound_volume, 35);
        assert_eq!(
            store.set_copy_sound_volume(500).unwrap().copy_sound_volume,
            100
        );
        assert_eq!(store.set_copy_sound_volume(0).unwrap().copy_sound_volume, 0);
        let reloaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(reloaded.copy_sound_volume, 0);
        assert!(reloaded.copy_sound);
        assert_eq!(clamp_copy_sound_volume(u32::MAX), 100);
    }

    #[test]
    fn retention_is_read_leniently() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"retention": {"image": 0, "gif": "soon", "video": 30, "removal": "shred"}}"#,
        )
        .unwrap();
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().retention,
            Retention {
                video: Some(30),
                ..Retention::default()
            }
        );
    }

    #[test]
    fn retention_is_saved_and_kept_whole() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        let chosen = Retention {
            image: Some(365),
            gif: Some(90),
            video: Some(7),
            removal: Removal::Permanent,
        };
        assert_eq!(store.set_retention(chosen).unwrap().retention, chosen);
        assert_eq!(load(&path, defaults(&dir)).unwrap().retention, chosen);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            json["retention"],
            serde_json::json!({ "image": 365, "gif": 90, "video": 7, "removal": "permanent" })
        );
    }

    #[test]
    fn retention_of_zero_days_is_refused() {
        let dir = TempDir::new().unwrap();
        let mut store = open_store(settings_path(&dir), defaults(&dir));
        let zero = Retention {
            gif: Some(0),
            ..Retention::default()
        };
        assert!(store.set_retention(zero).is_err());
        assert_eq!(store.get().retention, Retention::default());
    }

    #[test]
    fn permission_setup_is_off_by_default_and_read_leniently() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        assert_eq!(defaults(&dir).permissions, PermissionSetup::default());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"permissions": {"asked": true, "resume": "yes"}}"#,
        )
        .unwrap();
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().permissions,
            PermissionSetup {
                asked: true,
                resume: false,
            }
        );
    }

    #[test]
    fn permission_setup_is_saved() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        let setup = PermissionSetup {
            asked: true,
            resume: true,
        };
        assert_eq!(
            store.set_permission_setup(setup).unwrap().permissions,
            setup
        );
        assert_eq!(load(&path, defaults(&dir)).unwrap().permissions, setup);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            json["permissions"],
            serde_json::json!({ "asked": true, "resume": true })
        );
    }

    #[test]
    fn set_preferences_and_other_saves_keep_the_permission_setup() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        let setup = PermissionSetup {
            asked: true,
            resume: true,
        };
        store.set_permission_setup(setup).unwrap();
        let updated = store
            .set_preferences(Preferences {
                after_capture: AfterCapture::Editor,
                ..Preferences::default()
            })
            .unwrap();
        assert_eq!(updated.permissions, setup);
        let update: PreferencesUpdate =
            serde_json::from_str(r#"{"afterCapture": "nothing", "copyToClipboard": false}"#)
                .unwrap();
        assert_eq!(store.set_preferences(update).unwrap().permissions, setup);
        assert_eq!(store.set_show_in_dock(false).unwrap().permissions, setup);
        assert_eq!(load(&path, defaults(&dir)).unwrap().permissions, setup);
    }

    #[test]
    fn saved_file_uses_camel_case_keys() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        save(&path, &defaults(&dir)).unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(value.get("saveFolder").is_some(), "{value}");
        assert!(value["hotkeys"].get("region").is_some(), "{value}");
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn missing_and_unknown_keys_are_tolerated() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"futureKey": 3}"#).unwrap();
        assert_eq!(load(&path, defaults(&dir)).unwrap(), defaults(&dir));
    }

    #[test]
    fn empty_save_folder_falls_back_to_default() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"saveFolder": ""}"#).unwrap();
        assert_eq!(load(&path, defaults(&dir)).unwrap(), defaults(&dir));
    }

    #[test]
    fn corrupt_file_is_an_error_and_the_store_uses_defaults() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{not json").unwrap();
        assert!(matches!(
            load(&path, defaults(&dir)),
            Err(SettingsError::Parse(_))
        ));
        let store = open_store(path.clone(), defaults(&dir));
        assert_eq!(store.get(), &defaults(&dir));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");
    }

    #[test]
    fn set_save_folder_creates_the_folder_and_persists() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        let folder = dir.path().join("New").join("Captures");

        let updated = store.set_save_folder(folder.to_str().unwrap()).unwrap();

        assert_eq!(updated.save_folder, folder);
        assert!(folder.is_dir());
        assert_eq!(store.get().save_folder, folder);
        assert_eq!(load(&path, defaults(&dir)).unwrap().save_folder, folder);
    }

    #[test]
    fn set_save_folder_trims_whitespace() {
        let dir = TempDir::new().unwrap();
        let mut store = open_store(settings_path(&dir), defaults(&dir));
        let folder = dir.path().join("Trimmed");
        let input = format!("  {}  ", folder.display());
        assert_eq!(store.set_save_folder(&input).unwrap().save_folder, folder);
    }

    #[test]
    fn set_save_folder_rejects_empty_and_relative_paths() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));

        for input in ["", "   ", "relative/folder"] {
            assert!(matches!(
                store.set_save_folder(input),
                Err(SettingsError::Invalid(_))
            ));
        }
        assert_eq!(store.get(), &defaults(&dir));
        assert!(!path.exists(), "a rejected change must not write settings");
    }

    #[test]
    fn missing_and_empty_hotkeys_keep_their_defaults() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"hotkeys": {"region": "Ctrl+Shift+R", "window": " "}}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.hotkeys.region, "Ctrl+Shift+R");
        assert_eq!(loaded.hotkeys.window, Hotkeys::default().window);
        assert_eq!(loaded.hotkeys.screen, Hotkeys::default().screen);
        assert_eq!(loaded.hotkeys.all_in_one, Hotkeys::default().all_in_one);
        assert_eq!(loaded.hotkeys.steps, Hotkeys::default().steps);
        assert_eq!(
            loaded.hotkeys.steps,
            if cfg!(target_os = "macos") {
                "Cmd+Shift+8"
            } else {
                "Ctrl+Alt+Shift+PrintScreen"
            }
        );
    }

    #[test]
    fn recording_hotkeys_fill_in_unless_their_keys_are_taken_or_cleared() {
        let load = |hotkeys: serde_json::Value| {
            let stored: StoredHotkeys = serde_json::from_value(hotkeys).unwrap();
            stored.merge_onto(Hotkeys::default())
        };
        let defaults = Hotkeys::default();
        let old = load(serde_json::json!({ "region": "Ctrl+Shift+R" }));
        assert_eq!(old.record_pause, defaults.record_pause);
        assert_eq!(old.record_stop, defaults.record_stop);
        assert_eq!(old.record, "");
        let own = load(serde_json::json!({ "record": " Ctrl+Alt+R" }));
        assert_eq!(own.record, "Ctrl+Alt+R");

        let taken = load(serde_json::json!({ "region": defaults.record_stop }));
        assert_eq!(taken.region, defaults.record_stop);
        assert_eq!(taken.record_stop, "");
        assert_eq!(taken.record_pause, defaults.record_pause);
        assert!(taken.validated().is_ok());

        let chosen = load(serde_json::json!({ "recordPause": "", "recordStop": " F9 " }));
        assert_eq!(chosen.record_pause, "");
        assert_eq!(chosen.record_stop, "F9");
    }

    #[test]
    fn the_recording_size_is_standard_until_chosen_and_when_unreadable() {
        let size = |value: serde_json::Value| RecordingSettings::from_stored(value).size;
        assert_eq!(size(serde_json::json!({})), RecordingSize::Standard);
        assert_eq!(
            size(serde_json::json!({ "size": "huge" })),
            RecordingSize::Standard
        );
        assert_eq!(
            size(serde_json::json!({ "size": "full" })),
            RecordingSize::Full
        );
        assert_eq!(RecordingSize::Standard.max_width(), 1920);
        assert_eq!(RecordingSize::Full.max_width(), 3840);
    }

    #[test]
    fn the_all_in_one_hotkey_is_read_and_written_as_all_in_one() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"hotkeys": {"allInOne": "Ctrl+Shift+A"}}"#).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.hotkeys.all_in_one, "Ctrl+Shift+A");
        let value = serde_json::to_value(&loaded.hotkeys).unwrap();
        assert_eq!(value["allInOne"], "Ctrl+Shift+A");
    }

    #[test]
    fn set_hotkeys_persists_and_keeps_the_folder() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        let hotkeys = Hotkeys {
            screen: " Ctrl+Shift+F ".into(),
            ..Hotkeys::default()
        };

        let updated = store.set_hotkeys(&hotkeys).unwrap();

        assert_eq!(updated.hotkeys.screen, "Ctrl+Shift+F");
        assert_eq!(updated.save_folder, defaults(&dir).save_folder);
        assert_eq!(load(&path, defaults(&dir)).unwrap(), updated);
    }

    #[test]
    fn preferences_default_to_quick_access_and_copying() {
        let dir = TempDir::new().unwrap();
        let settings = defaults(&dir);
        assert_eq!(
            settings.preferences.after_capture,
            AfterCapture::QuickAccess
        );
        assert!(settings.preferences.copy_to_clipboard);
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"saveFolder": "/data/shots"}"#).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.preferences, Preferences::default());
        assert_eq!(loaded.save_folder, PathBuf::from("/data/shots"));
    }

    #[test]
    fn set_preferences_persists_beside_the_other_settings() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        let updated = store
            .set_preferences(Preferences {
                after_capture: AfterCapture::Editor,
                copy_to_clipboard: false,
                ai: AiSettings::default(),
                region_toolbar: true,
                toolbar_tick: true,
            })
            .unwrap();
        assert_eq!(updated.preferences.after_capture, AfterCapture::Editor);
        assert_eq!(load(&path, defaults(&dir)).unwrap(), updated);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["afterCapture"], "editor");
        assert_eq!(json["copyToClipboard"], false);
        assert_eq!(json["regionToolbar"], true);
        assert_eq!(json["toolbarTick"], true);
        assert!(updated.preferences.region_toolbar && updated.preferences.toolbar_tick);
        assert!(json["hotkeys"]["text"].is_string());
    }

    #[test]
    fn the_first_run_ends_once_the_file_is_written() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        assert!(store.is_first_run());
        store.finish_first_run().unwrap();
        assert!(!store.is_first_run());
        let mut expected = defaults(&dir);
        expected.preferences.ai.notice_pending = true;
        assert!(!store.get().preferences.region_toolbar);
        assert_eq!(load(&path, defaults(&dir)).unwrap(), expected);

        let again = open_store(path, defaults(&dir));
        assert!(!again.is_first_run());
        assert!(!again.get().preferences.region_toolbar);
    }

    #[test]
    fn an_update_keeps_the_bare_region_capture_and_no_tick() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"afterCapture": "editor"}"#).unwrap();
        let mut store = open_store(path.clone(), defaults(&dir));
        assert!(!store.is_first_run());
        store.finish_first_run().unwrap();
        let preferences = &store.get().preferences;
        assert!(!preferences.region_toolbar);
        assert!(!preferences.toolbar_tick);
        let loaded = load(&path, defaults(&dir)).unwrap().preferences;
        assert!(!loaded.region_toolbar);
        assert!(!loaded.toolbar_tick);
    }

    #[test]
    fn set_preferences_without_the_toolbar_settings_keeps_them() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        store
            .set_preferences(Preferences {
                region_toolbar: true,
                toolbar_tick: true,
                ..Preferences::default()
            })
            .unwrap();
        let update: PreferencesUpdate =
            serde_json::from_str(r#"{"afterCapture": "editor", "copyToClipboard": true}"#).unwrap();
        let updated = store.set_preferences(update).unwrap();
        assert!(updated.preferences.region_toolbar);
        assert!(updated.preferences.toolbar_tick);
        let update: PreferencesUpdate = serde_json::from_str(
            r#"{"afterCapture": "editor", "copyToClipboard": true, "regionToolbar": false}"#,
        )
        .unwrap();
        let updated = store.set_preferences(update).unwrap();
        assert!(!updated.preferences.region_toolbar);
        assert!(updated.preferences.toolbar_tick);
        assert_eq!(load(&path, defaults(&dir)).unwrap(), updated);
    }

    #[test]
    fn set_hotkeys_rejects_duplicates_without_writing() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        let hotkeys = Hotkeys {
            window: Hotkeys::default().region,
            ..Hotkeys::default()
        };
        assert!(matches!(
            store.set_hotkeys(&hotkeys),
            Err(SettingsError::Invalid(_))
        ));
        assert!(!path.exists());
    }

    #[test]
    fn ai_is_off_by_default_and_old_files_keep_it_off() {
        let dir = TempDir::new().unwrap();
        let ai = defaults(&dir).preferences.ai;
        assert!(!ai.enabled);
        assert!(ai.tidy_text);
        assert!(!ai.tidies_text());
        assert!(
            AiSettings {
                enabled: true,
                ..ai.clone()
            }
            .tidies_text()
        );
        assert_eq!(ai.endpoint, "http://localhost:11434/v1");
        assert_eq!(ai.model, "qwen3-vl:4b");
        assert_eq!(ai.api_key, None);
        assert!(ai.new_captures_only);

        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"copyToClipboard": false}"#).unwrap();
        assert_eq!(load(&path, defaults(&dir)).unwrap().preferences.ai, ai);
        fs::write(&path, r#"{"ai": {"enabled": true, "model": "llava"}}"#).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().preferences.ai;
        assert!(loaded.enabled);
        assert_eq!(loaded.model, "llava");
        assert_eq!(loaded.endpoint, "http://localhost:11434/v1");
    }

    #[test]
    fn a_saved_model_survives_the_new_default() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"ai": {"enabled": true, "provider": "endpoint", "model": "qwen2.5vl:7b"}}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap().preferences.ai;
        assert_eq!(loaded.model, "qwen2.5vl:7b");
        assert_ne!(DEFAULT_AI_MODEL, "qwen2.5vl:7b");
    }

    #[test]
    fn ai_settings_serialize_in_the_frontends_spelling() {
        let dir = TempDir::new().unwrap();
        let json = serde_json::to_value(defaults(&dir)).unwrap();
        assert_eq!(
            json["ai"],
            serde_json::json!({
                "enabled": false,
                "provider": null,
                "endpoint": "http://localhost:11434/v1",
                "model": "qwen3-vl:4b",
                "claudeModel": "haiku",
                "codexModel": "",
                "apiKey": null,
                "newCapturesOnly": true,
                "tidyText": true,
                "noticePending": false,
                "apiKeyStorage": "settingsFile",
            })
        );
    }

    #[test]
    fn set_preferences_without_ai_keeps_the_current_ai_settings() {
        let dir = TempDir::new().unwrap();
        let mut store = open_store(settings_path(&dir), defaults(&dir));
        let ai = AiSettings {
            enabled: true,
            model: "llava".into(),
            ..AiSettings::default()
        };
        store
            .set_preferences(Preferences {
                ai: ai.clone(),
                ..Preferences::default()
            })
            .unwrap();
        let update: PreferencesUpdate =
            serde_json::from_str(r#"{"afterCapture": "editor", "copyToClipboard": true}"#).unwrap();
        let updated = store.set_preferences(update).unwrap();
        assert_eq!(updated.preferences.after_capture, AfterCapture::Editor);
        assert_eq!(updated.preferences.ai, ai);
    }

    #[test]
    fn ai_settings_are_tidied_and_checked_when_on() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        let with = |ai: AiSettings| Preferences {
            ai,
            ..Preferences::default()
        };
        let updated = store
            .set_preferences(with(AiSettings {
                automatic_descriptions: None,
                enabled: true,
                provider: Some(AiProvider::Endpoint),
                endpoint: " https://api.example.com/v1/ ".into(),
                model: " gpt-4o-mini ".into(),
                claude_model: " claude-sonnet-4-5 ".into(),
                codex_model: " \"gpt 5\" ".into(),
                api_key: Some("  ".into()),
                new_captures_only: false,
                tidy_text: false,
                notice_pending: false,
                api_key_storage: ApiKeyStorage::Keychain,
            }))
            .unwrap();
        let ai = &updated.preferences.ai;
        assert_eq!(ai.claude_model, "claude-sonnet-4-5");
        assert_eq!(ai.codex_model, "gpt5");
        assert_eq!(ai.endpoint, "https://api.example.com/v1");
        assert_eq!(ai.model, "gpt-4o-mini");
        assert_eq!(ai.api_key, None);
        assert_eq!(ai.api_key_storage, ApiKeyStorage::SettingsFile);
        assert!(!ai.tidy_text);
        assert!(!ai.tidies_text());
        assert!(
            !load(&path, defaults(&dir))
                .unwrap()
                .preferences
                .ai
                .tidy_text
        );

        for bad in [
            AiSettings {
                enabled: true,
                endpoint: "localhost:11434".into(),
                ..AiSettings::default()
            },
            AiSettings {
                enabled: true,
                model: " ".into(),
                ..AiSettings::default()
            },
        ] {
            assert!(matches!(
                store.set_preferences(with(bad)),
                Err(SettingsError::Invalid(_))
            ));
        }
        store
            .set_preferences(with(AiSettings {
                endpoint: String::new(),
                ..AiSettings::default()
            }))
            .unwrap();
    }

    #[test]
    fn the_cli_providers_need_no_endpoint_or_model() {
        let dir = TempDir::new().unwrap();
        let mut store = open_store(settings_path(&dir), defaults(&dir));
        let updated = store
            .set_preferences(Preferences {
                ai: AiSettings {
                    enabled: true,
                    provider: Some(AiProvider::ClaudeCode),
                    endpoint: String::new(),
                    model: " ".into(),
                    ..AiSettings::default()
                },
                ..Preferences::default()
            })
            .unwrap();
        let ai = &updated.preferences.ai;
        assert_eq!(ai.provider(), AiProvider::ClaudeCode);
        assert_eq!(ai.model_label(), "claude-code/haiku");
        let picked = AiSettings {
            provider: Some(AiProvider::ClaudeCode),
            claude_model: "opus".into(),
            ..AiSettings::default()
        };
        assert_eq!(picked.model_label(), "claude-code/opus");
        let codex = AiSettings {
            provider: Some(AiProvider::Codex),
            codex_model: "gpt-5-mini".into(),
            ..AiSettings::default()
        };
        assert_eq!(codex.model_label(), "codex/gpt-5-mini");
        assert_eq!(
            AiSettings {
                claude_model: " ".into(),
                ..AiSettings::default()
            }
            .claude_model(),
            "haiku"
        );
        let codex = store
            .set_preferences(Preferences {
                ai: AiSettings {
                    provider: Some(AiProvider::Codex),
                    ..ai.clone()
                },
                ..Preferences::default()
            })
            .unwrap();
        assert_eq!(codex.preferences.ai.provider(), AiProvider::Codex);
        assert!(matches!(
            store.set_preferences(Preferences {
                ai: AiSettings {
                    provider: Some(AiProvider::Endpoint),
                    ..ai.clone()
                },
                ..Preferences::default()
            }),
            Err(SettingsError::Invalid(_))
        ));
    }

    #[test]
    fn providers_are_read_leniently_and_default_to_the_endpoint() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let read = |text: &str| {
            fs::write(&path, text).unwrap();
            load(&path, defaults(&dir)).unwrap().preferences.ai
        };
        let claude = read(r#"{"ai": {"enabled": true, "provider": "claudeCode"}}"#);
        assert_eq!(claude.provider, Some(AiProvider::ClaudeCode));
        let codex = read(r#"{"ai": {"enabled": true, "provider": "codex"}}"#);
        assert_eq!(codex.provider, Some(AiProvider::Codex));
        let old = read(r#"{"ai": {"enabled": true, "model": "llava"}}"#);
        assert_eq!(old.provider, None);
        assert_eq!(old.provider(), AiProvider::Endpoint);
        assert_eq!(old.model_label(), "llava");
        let newer = read(r#"{"ai": {"enabled": true, "provider": "someday", "model": "x"}}"#);
        assert_eq!(newer.provider, None);
        assert_eq!(newer.model, "x");
        assert!(newer.enabled);
    }

    #[test]
    fn the_notice_is_kept_by_settings_saves_and_cleared_by_dismissing() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        store.finish_first_run().unwrap();
        let mut stale = store.get().preferences.clone();
        stale.ai.notice_pending = false;
        stale.after_capture = AfterCapture::Editor;
        assert!(
            store
                .set_preferences(stale)
                .unwrap()
                .preferences
                .ai
                .notice_pending
        );

        let dismissed = store.dismiss_ai_notice().unwrap();
        assert!(!dismissed.preferences.ai.notice_pending);
        assert!(
            !load(&path, defaults(&dir))
                .unwrap()
                .preferences
                .ai
                .notice_pending
        );
        let mut stale = store.get().preferences.clone();
        stale.ai.notice_pending = true;
        assert!(
            !store
                .set_preferences(stale)
                .unwrap()
                .preferences
                .ai
                .notice_pending
        );
    }

    #[test]
    fn an_upgraded_claude_code_user_keeps_every_ai_choice() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let before = r#"{"ai": {"enabled": true, "provider": "claudeCode", "claudeModel": "sonnet", "newCapturesOnly": true, "tidyText": false, "noticePending": true}}"#;
        fs::write(&path, before).unwrap();
        let mut store = open_store(path.clone(), defaults(&dir));

        assert!(!store.is_first_run());
        store.finish_first_run().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        let ai = store.get().preferences.ai.clone();
        assert!(ai.enabled && ai.describes());
        assert_eq!(ai.provider, Some(AiProvider::ClaudeCode));
        assert_eq!(ai.claude_model(), "sonnet");
        assert!(ai.new_captures_only);
        assert!(!ai.tidies_text());
        assert!(ai.notice_pending);
        assert_eq!(ai.automatic_descriptions, None);

        store
            .set_preferences(Preferences {
                after_capture: AfterCapture::Editor,
                ai: ai.clone(),
                ..Preferences::default()
            })
            .unwrap();
        let on_disk = ai_on_disk(&path);
        assert_eq!(on_disk["provider"], "claudeCode");
        assert_eq!(on_disk["claudeModel"], "sonnet");
        assert_eq!(on_disk["enabled"], true);
        assert_eq!(on_disk.get("automaticDescriptions"), None, "{on_disk}");
        assert_eq!(
            open_store(path.clone(), defaults(&dir))
                .get()
                .preferences
                .ai,
            store.get().preferences.ai
        );
    }

    #[test]
    fn a_disabled_endpoint_user_stays_disabled_with_their_key() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"ai": {"enabled": false, "endpoint": "https://api.openai.com/v1", "model": "gpt-5-mini"}}"#,
        )
        .unwrap();
        let keys = MemoryKeyStore::with_key("sk-old");
        let store = SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys));
        let ai = &store.get().preferences.ai;
        assert!(!ai.enabled && !ai.describes());
        assert_eq!(ai.provider, None);
        assert_eq!(ai.provider(), AiProvider::Endpoint);
        assert_eq!(ai.model, "gpt-5-mini");
        assert_eq!(ai.api_key.as_deref(), Some("sk-old"));
        assert_eq!(ai.api_key_storage, ApiKeyStorage::Keychain);
    }

    #[test]
    fn a_new_user_is_invited_once_and_turning_ai_on_ends_the_invitation() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        assert!(store.is_first_run());
        store.finish_first_run().unwrap();
        let ai = store.get().preferences.ai.clone();
        assert!(ai.notice_pending && !ai.enabled && ai.provider.is_none());
        assert!(
            open_store(path.clone(), defaults(&dir))
                .get()
                .preferences
                .ai
                .notice_pending
        );

        let on = store
            .set_preferences(Preferences {
                ai: AiSettings {
                    enabled: true,
                    provider: Some(AiProvider::ClaudeCode),
                    ..ai
                },
                ..Preferences::default()
            })
            .unwrap();
        assert!(!on.preferences.ai.notice_pending);
        assert_eq!(ai_on_disk(&path)["noticePending"], false);
    }

    #[test]
    fn a_failed_save_keeps_the_saved_provider_key_and_endpoint() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let keys = MemoryKeyStore::default();
        let mut store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        let saved = store.set_preferences(with_key(Some("sk-1"))).unwrap();
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path.parent().unwrap(), "not a folder").unwrap();

        let mut next = with_key(Some("sk-2"));
        next.ai.endpoint = "https://openrouter.ai/api/v1".into();
        next.ai.provider = Some(AiProvider::Endpoint);
        assert!(store.set_preferences(next).is_err());

        assert_eq!(store.get(), &saved);
        assert_eq!(
            keys.get(&key_account(&saved.preferences.ai, saved.ai_key_slot)),
            Ok(Some("sk-1".into()))
        );
        assert_eq!(keys.stored().as_deref(), Some("sk-1"));
    }

    #[test]
    fn clearing_a_key_the_keychain_will_not_remove_fails_the_save() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let keys = MemoryKeyStore::default();
        let mut store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        let saved = store.set_preferences(with_key(Some("sk-1"))).unwrap();
        let holding = key_account(&saved.preferences.ai, saved.ai_key_slot);
        keys.refuse_delete(&holding);

        assert!(matches!(
            store.set_preferences(with_key(None)),
            Err(SettingsError::Invalid(_))
        ));

        assert_eq!(store.get(), &saved);
        assert_eq!(keys.get(&holding), Ok(Some("sk-1".into())));
        let again = SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys));
        assert_eq!(again.get().preferences.ai.api_key.as_deref(), Some("sk-1"));
    }

    #[test]
    fn a_key_is_scoped_to_its_endpoint_and_survives_a_restart() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let keys = MemoryKeyStore::default();
        let mut store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        store.set_preferences(with_key(Some("sk-1"))).unwrap();

        let mut moved = with_key(None);
        moved.ai.endpoint = "https://openrouter.ai/api/v1".into();
        let updated = store.set_preferences(moved).unwrap();
        assert_eq!(updated.preferences.ai.api_key, None);
        assert_eq!(keys.stored(), None);

        let mut keyed = updated.preferences.clone();
        keyed.ai.api_key = Some("sk-2".into());
        let updated = store.set_preferences(keyed).unwrap();
        let again = SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys));
        assert_eq!(again.get(), &updated);
        assert_eq!(again.get().preferences.ai.api_key.as_deref(), Some("sk-2"));
    }

    #[test]
    fn the_api_key_is_saved_in_the_keychain_and_not_the_file() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let keys = MemoryKeyStore::default();
        let mut store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));

        let updated = store.set_preferences(with_key(Some(" sk-1 "))).unwrap();

        assert_eq!(keys.stored().as_deref(), Some("sk-1"));
        let ai = &updated.preferences.ai;
        assert_eq!(ai.api_key.as_deref(), Some("sk-1"));
        assert_eq!(ai.api_key_storage, ApiKeyStorage::Keychain);
        let on_disk = ai_on_disk(&path);
        assert_eq!(on_disk.get("apiKey"), None, "{on_disk}");
        assert_eq!(on_disk.get("apiKeyStorage"), None, "{on_disk}");
        assert_eq!(on_disk["model"], "gpt-5-mini");
        let json = serde_json::to_value(&updated).unwrap();
        assert_eq!(json["ai"]["apiKey"], "sk-1");
        assert_eq!(json["ai"]["apiKeyStorage"], "keychain");

        let again =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        assert_eq!(again.get(), &updated);

        let cleared = store.set_preferences(with_key(None)).unwrap();
        assert_eq!(cleared.preferences.ai.api_key, None);
        assert_eq!(keys.stored(), None);
        assert_eq!(ai_on_disk(&path).get("apiKey"), None);
    }

    #[test]
    fn saving_other_settings_leaves_the_keychain_alone() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let keys = MemoryKeyStore::default();
        let mut store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        store.set_preferences(with_key(Some("sk-1"))).unwrap();
        keys.set_broken(true);
        let mut same = with_key(Some("sk-1"));
        same.after_capture = AfterCapture::Editor;
        let updated = store.set_preferences(same).unwrap();
        assert_eq!(
            updated.preferences.ai.api_key_storage,
            ApiKeyStorage::Keychain
        );
        store
            .set_save_folder(dir.path().join("Shots").to_str().unwrap())
            .unwrap();
        assert_eq!(ai_on_disk(&path).get("apiKey"), None);
    }

    #[test]
    fn a_key_in_the_file_moves_into_the_keychain_on_start() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"copyToClipboard": false, "ai": {"enabled": true, "model": "llava", "apiKey": "sk-old"}}"#,
        )
        .unwrap();
        let keys = MemoryKeyStore::with_key("sk-stale");

        let store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));

        assert_eq!(keys.stored().as_deref(), Some("sk-old"));
        let ai = &store.get().preferences.ai;
        assert_eq!(ai.api_key.as_deref(), Some("sk-old"));
        assert_eq!(ai.api_key_storage, ApiKeyStorage::Keychain);
        let on_disk = ai_on_disk(&path);
        assert_eq!(on_disk.get("apiKey"), None, "{on_disk}");
        assert_eq!(on_disk["model"], "llava");
        assert_eq!(on_disk["enabled"], true);
        assert!(
            !load(&path, defaults(&dir))
                .unwrap()
                .preferences
                .copy_to_clipboard
        );
        assert!(!store.is_first_run());

        let again = SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys));
        assert_eq!(
            again.get().preferences.ai.api_key.as_deref(),
            Some("sk-old")
        );
    }

    #[test]
    fn opening_without_a_key_writes_nothing() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let store = SettingsStore::open_with_keys(
            path.clone(),
            defaults(&dir),
            Box::new(MemoryKeyStore::with_key("sk-1")),
        );
        assert!(store.is_first_run());
        assert!(!path.exists());
        assert_eq!(store.get().preferences.ai.api_key.as_deref(), Some("sk-1"));

        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"ai": {"enabled": true, "model": "llava"}}"#).unwrap();
        SettingsStore::open_with_keys(
            path.clone(),
            defaults(&dir),
            Box::new(MemoryKeyStore::default()),
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            r#"{"ai": {"enabled": true, "model": "llava"}}"#
        );
    }

    #[test]
    fn without_a_keychain_the_key_stays_in_the_file() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = r#"{"ai": {"enabled": true, "model": "llava", "apiKey": "sk-old"}}"#;
        fs::write(&path, text).unwrap();
        let keys = MemoryKeyStore::unavailable();

        let mut store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));

        let ai = &store.get().preferences.ai;
        assert_eq!(ai.api_key.as_deref(), Some("sk-old"));
        assert_eq!(ai.api_key_storage, ApiKeyStorage::SettingsFile);
        assert_eq!(fs::read_to_string(&path).unwrap(), text);

        let updated = store.set_preferences(with_key(Some("sk-new"))).unwrap();
        assert_eq!(
            updated.preferences.ai.api_key_storage,
            ApiKeyStorage::SettingsFile
        );
        assert_eq!(ai_on_disk(&path)["apiKey"], "sk-new");
        assert_eq!(ai_on_disk(&path).get("apiKeyStorage"), None);
        assert_eq!(keys.stored(), None);
        let json = serde_json::to_value(&updated).unwrap();
        assert_eq!(json["ai"]["apiKeyStorage"], "settingsFile");
    }

    #[test]
    fn a_keychain_that_fails_on_save_keeps_the_key_in_the_file() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let keys = MemoryKeyStore::default();
        let mut store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        assert_eq!(
            store.get().preferences.ai.api_key_storage,
            ApiKeyStorage::Keychain
        );
        keys.set_broken(true);

        let updated = store.set_preferences(with_key(Some("sk-1"))).unwrap();

        assert_eq!(
            updated.preferences.ai.api_key_storage,
            ApiKeyStorage::SettingsFile
        );
        assert_eq!(ai_on_disk(&path)["apiKey"], "sk-1");
        keys.set_broken(false);
        let again =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        assert_eq!(keys.stored().as_deref(), Some("sk-1"));
        assert_eq!(again.get().preferences.ai.api_key.as_deref(), Some("sk-1"));
        assert_eq!(ai_on_disk(&path).get("apiKey"), None);
    }

    #[test]
    fn a_cleared_key_that_the_keychain_cannot_remove_fails_the_save() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let keys = MemoryKeyStore::default();
        let mut store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        store.set_preferences(with_key(Some("sk-1"))).unwrap();
        keys.set_broken(true);

        assert!(matches!(
            store.set_preferences(with_key(None)),
            Err(SettingsError::Invalid(_))
        ));

        assert_eq!(store.get().preferences.ai.api_key.as_deref(), Some("sk-1"));
        assert_eq!(keys.stored().as_deref(), Some("sk-1"));
        keys.set_broken(false);
        store.set_preferences(with_key(None)).unwrap();
        assert_eq!(keys.stored(), None);
        let again =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        assert_eq!(again.get().preferences.ai.api_key, None);
    }

    #[test]
    fn clearing_a_key_after_a_fallback_removes_the_keychains_copy() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let keys = MemoryKeyStore::default();
        let mut store =
            SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys.clone()));
        store.set_preferences(with_key(Some("sk-1"))).unwrap();
        keys.set_broken(true);
        let fell_back = store.set_preferences(with_key(Some("sk-2"))).unwrap();
        assert_eq!(
            fell_back.preferences.ai.api_key_storage,
            ApiKeyStorage::SettingsFile
        );
        keys.set_broken(false);

        store.set_preferences(with_key(None)).unwrap();

        assert_eq!(keys.stored(), None);
        assert_eq!(ai_on_disk(&path).get("apiKey"), None);
        let again = SettingsStore::open_with_keys(path.clone(), defaults(&dir), Box::new(keys));
        assert_eq!(again.get().preferences.ai.api_key, None);
    }

    #[test]
    fn a_key_missed_while_the_keychain_was_locked_is_read_once_it_opens() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let keys = MemoryKeyStore::locked_with_key("sk-1");
        let mut store = SettingsStore::open_with_keys(path, defaults(&dir), Box::new(keys.clone()));
        let ai = |store: &SettingsStore| store.get().preferences.ai.clone();
        assert_eq!(ai(&store).api_key, None);
        assert_eq!(ai(&store).api_key_storage, ApiKeyStorage::Locked);
        assert!(store.unread_key(Duration::from_secs(60)).is_none());

        let unread = store.unread_key(Duration::ZERO).unwrap();
        assert!(!store.key_read(&unread, unread.read()));
        assert_eq!(ai(&store).api_key_storage, ApiKeyStorage::Locked);

        keys.set_broken(false);
        assert!(store.key_read(&unread, unread.read()));
        assert_eq!(ai(&store).api_key.as_deref(), Some("sk-1"));
        assert_eq!(ai(&store).api_key_storage, ApiKeyStorage::Keychain);
        assert!(store.unread_key(Duration::ZERO).is_none());
        assert_eq!(keys.stored().as_deref(), Some("sk-1"));
    }

    #[test]
    fn a_late_answer_never_replaces_a_key_typed_meanwhile() {
        let dir = TempDir::new().unwrap();
        let keys = MemoryKeyStore::locked_with_key("sk-old");
        let mut store = SettingsStore::open_with_keys(
            settings_path(&dir),
            defaults(&dir),
            Box::new(keys.clone()),
        );
        let unread = store.unread_key(Duration::ZERO).unwrap();
        keys.set_broken(false);
        let read = unread.read();
        store.set_preferences(with_key(Some("sk-new"))).unwrap();
        assert!(!store.key_read(&unread, read));
        assert_eq!(
            store.get().preferences.ai.api_key.as_deref(),
            Some("sk-new")
        );
    }

    #[test]
    fn without_a_keychain_the_key_can_still_be_cleared() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = SettingsStore::open_with_keys(
            path.clone(),
            defaults(&dir),
            Box::new(MemoryKeyStore::unavailable()),
        );
        store.set_preferences(with_key(Some("sk-1"))).unwrap();
        let cleared = store.set_preferences(with_key(None)).unwrap();
        assert_eq!(cleared.preferences.ai.api_key, None);
        assert_eq!(ai_on_disk(&path).get("apiKey"), None);
    }

    fn editor_preferences() -> EditorPreferences {
        EditorPreferences {
            color: Some("#30a46c".into()),
            highlighter_color: Some("#f5a524".into()),
            tool: Some("rect".into()),
            widths: BTreeMap::from([
                ("arrow".to_owned(), 8),
                ("text".to_owned(), 48),
                ("step".to_owned(), 24),
            ]),
            fill: Some(true),
            text_background: Some(false),
            text_style: Some("outline".into()),
            blur_mode: Some("blur".into()),
            stamp: Some("keycap:Ctrl".into()),
            backdrop: Some(serde_json::json!({
                "fill": "aurora", "padding": 48, "radius": 36, "shadow": true, "aspect": "16:9"
            })),
            auto_backdrop: None,
            show_pointer: None,
            backdrop_presets: Vec::new(),
            favorite_colors: Vec::new(),
            window_size: None,
        }
    }

    fn preset(id: &str, name: &str) -> BackdropPreset {
        BackdropPreset {
            id: id.into(),
            name: name.into(),
            backdrop: serde_json::json!({
                "fill": "ocean", "padding": 40, "radius": 12, "shadow": true
            }),
        }
    }

    #[test]
    fn editor_preferences_round_trip_beside_the_other_settings() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        store
            .set_preferences(Preferences {
                after_capture: AfterCapture::Editor,
                copy_to_clipboard: false,
                ..Preferences::default()
            })
            .unwrap();

        let saved = store
            .set_editor_preferences(&EditorPreferences::default(), editor_preferences())
            .unwrap();

        assert_eq!(saved, editor_preferences());
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor, editor_preferences());
        assert_eq!(loaded.preferences.after_capture, AfterCapture::Editor);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["editor"]["highlighterColor"], "#f5a524");
        assert_eq!(json["editor"]["textBackground"], false);
        assert_eq!(json["editor"]["textStyle"], "outline");
        assert_eq!(json["editor"]["blurMode"], "blur");
        assert_eq!(json["editor"]["stamp"], "keycap:Ctrl");
        assert_eq!(json["editor"]["widths"]["text"], 48);
        assert_eq!(json["editor"]["backdrop"]["aspect"], "16:9");
    }

    #[test]
    fn a_file_without_an_editor_section_loads_empty_editor_preferences() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#"{"saveFolder": "/data/shots", "afterCapture": "nothing"}"#,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor, EditorPreferences::default());
        assert_eq!(loaded.preferences.after_capture, AfterCapture::Nothing);
    }

    #[test]
    fn empty_editor_preferences_write_an_empty_section() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        save(&path, &defaults(&dir)).unwrap();
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["editor"], serde_json::json!({}));
    }

    #[test]
    fn partial_and_mistyped_editor_keys_keep_the_rest() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r##"{
                "hotkeys": {"region": "Ctrl+Shift+R"},
                "editor": {
                    "color": "#e5484d",
                    "highlighterColor": 42,
                    "fill": "yes",
                    "textStyle": 3,
                    "stamp": 7,
                    "widths": {"arrow": 6, "line": -2, "rect": 2.5, "text": "big"},
                    "backdrop": {"fill": "ocean"},
                    "autoBackdrop": "on"
                }
            }"##,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(
            loaded.editor,
            EditorPreferences {
                color: Some("#e5484d".into()),
                widths: BTreeMap::from([("arrow".to_owned(), 6)]),
                backdrop: Some(serde_json::json!({"fill": "ocean"})),
                ..EditorPreferences::default()
            }
        );
        assert_eq!(loaded.hotkeys.region, "Ctrl+Shift+R");
    }

    #[test]
    fn an_editor_section_that_is_not_an_object_is_ignored() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"editor": 3, "copyToClipboard": false}"#).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor, EditorPreferences::default());
        assert!(!loaded.preferences.copy_to_clipboard);
    }

    #[test]
    fn changing_other_settings_keeps_the_editor_preferences() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        store
            .set_editor_preferences(&EditorPreferences::default(), editor_preferences())
            .unwrap();
        store
            .set_save_folder(dir.path().join("Elsewhere").to_str().unwrap())
            .unwrap();
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().editor,
            editor_preferences()
        );
    }

    #[test]
    fn a_backdrop_that_is_not_an_object_is_dropped() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = r#"{"editor": {"backdrop": "ocean", "autoBackdrop": true}}"#;
        fs::write(&path, text).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.backdrop, None);
        assert_eq!(loaded.editor.auto_backdrop, Some(true));
    }

    #[test]
    fn the_editor_size_is_remembered_and_kept_by_the_editor() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        assert_eq!(store.get().editor.window_size, None);

        store.set_editor_window_size((1400, 900)).unwrap();
        store.set_editor_window_size((1400, 900)).unwrap();
        let saved = store
            .set_editor_preferences(&EditorPreferences::default(), editor_preferences())
            .unwrap();
        assert_eq!(saved.window_size, Some((1400, 900)));
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.window_size, Some((1400, 900)));

        let mut json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        json["editor"]["windowSize"] = "wide".into();
        fs::write(&path, json.to_string()).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.window_size, None);
        assert_eq!(loaded.editor.color, editor_preferences().color);
    }

    #[test]
    fn show_pointer_is_off_until_set_and_kept_by_the_editor() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        assert_eq!(store.get().editor.show_pointer, None);

        let updated = store.set_show_pointer(true).unwrap();
        assert_eq!(updated.editor.show_pointer, Some(true));
        let saved = store
            .set_editor_preferences(&EditorPreferences::default(), editor_preferences())
            .unwrap();
        assert_eq!(saved.show_pointer, Some(true));
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["editor"]["showPointer"], true);

        store.set_show_pointer(false).unwrap();
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().editor.show_pointer,
            Some(false)
        );
    }

    #[test]
    fn auto_backdrop_is_set_by_settings_and_kept_by_the_editor() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        store
            .set_editor_preferences(&EditorPreferences::default(), editor_preferences())
            .unwrap();

        let updated = store.set_auto_backdrop(true).unwrap();
        assert_eq!(updated.editor.auto_backdrop, Some(true));
        assert_eq!(updated.editor.backdrop, editor_preferences().backdrop);

        let saved = store
            .set_editor_preferences(
                &editor_preferences(),
                EditorPreferences {
                    color: Some("#0090ff".into()),
                    ..editor_preferences()
                },
            )
            .unwrap();
        assert_eq!(saved.auto_backdrop, Some(true));
        assert_eq!(saved.color.as_deref(), Some("#0090ff"));

        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.auto_backdrop, Some(true));
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["editor"]["autoBackdrop"], true);

        store.set_auto_backdrop(false).unwrap();
        assert_eq!(
            load(&path, defaults(&dir)).unwrap().editor.auto_backdrop,
            Some(false)
        );
    }

    #[test]
    fn backdrop_presets_are_read_key_by_key() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r##"{"editor": {"color": "#e5484d", "backdropPresets": [
                {"id": "p1", "name": "House", "backdrop": {"fill": "ocean", "padding": 40, "radius": 12, "shadow": true}},
                {"id": "p2", "name": "No backdrop", "backdrop": "ocean"},
                {"id": 3, "name": "Bad id", "backdrop": {}},
                {"name": "No id", "backdrop": {}},
                "junk"
            ]}}"##,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.backdrop_presets, vec![preset("p1", "House")]);
        assert_eq!(loaded.editor.color.as_deref(), Some("#e5484d"));

        fs::write(
            &path,
            r##"{"editor": {"color": "#e5484d", "backdropPresets": {"id": "p1"}}}"##,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert!(loaded.editor.backdrop_presets.is_empty());
        assert_eq!(loaded.editor.color.as_deref(), Some("#e5484d"));
    }

    #[test]
    fn at_most_24_backdrop_presets_are_read() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let presets: Vec<_> = (0..30)
            .map(|i| preset(&format!("p{i}"), &format!("Preset {i}")))
            .collect();
        let text = serde_json::json!({"editor": {"backdropPresets": presets}}).to_string();
        fs::write(&path, text).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.backdrop_presets.len(), MAX_BACKDROP_PRESETS);
        assert_eq!(loaded.editor.backdrop_presets[0].id, "p0");
    }

    #[test]
    fn the_editors_saves_keep_the_backdrop_presets() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        store
            .set_backdrop_presets(vec![preset("p1", "House")])
            .unwrap();

        let saved = store
            .set_editor_preferences(&EditorPreferences::default(), editor_preferences())
            .unwrap();
        assert_eq!(saved.backdrop_presets, vec![preset("p1", "House")]);
        assert_eq!(saved.color, editor_preferences().color);
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.backdrop_presets, vec![preset("p1", "House")]);
    }

    #[test]
    fn set_backdrop_presets_replaces_the_whole_list() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        store
            .set_editor_preferences(&EditorPreferences::default(), editor_preferences())
            .unwrap();
        store.set_auto_backdrop(true).unwrap();

        let kept = store
            .set_backdrop_presets(vec![preset("p1", "House"), preset("p2", "House")])
            .unwrap();
        assert_eq!(kept, vec![preset("p1", "House"), preset("p2", "House")]);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["editor"]["backdropPresets"][1]["id"], "p2");
        assert_eq!(
            json["editor"]["backdropPresets"][0]["backdrop"]["fill"],
            "ocean"
        );

        let kept = store
            .set_backdrop_presets(vec![preset("p2", "Renamed")])
            .unwrap();
        assert_eq!(kept, vec![preset("p2", "Renamed")]);
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(
            loaded.editor.backdrop_presets,
            vec![preset("p2", "Renamed")]
        );
        assert_eq!(loaded.editor.backdrop, editor_preferences().backdrop);
        assert_eq!(loaded.editor.auto_backdrop, Some(true));

        assert!(store.set_backdrop_presets(Vec::new()).unwrap().is_empty());
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["editor"].get("backdropPresets"), None);
    }

    #[test]
    fn set_backdrop_presets_keeps_at_most_24_with_object_backdrops() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path, defaults(&dir));
        let mut presets = vec![BackdropPreset {
            backdrop: serde_json::json!("ocean"),
            ..preset("bad", "Bad")
        }];
        presets.extend((0..30).map(|i| preset(&format!("p{i}"), "Preset")));
        let kept = store.set_backdrop_presets(presets).unwrap();
        assert_eq!(kept.len(), MAX_BACKDROP_PRESETS);
        assert_eq!(kept[0].id, "p0");
    }

    #[test]
    fn favorite_colors_are_read_key_by_key() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r##"{"editor": {"color": "#e5484d", "favoriteColors": ["#FF8800", 3, "red", "#ff8800", "#123abc"]}}"##,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.favorite_colors, vec!["#ff8800", "#123abc"]);
        assert_eq!(loaded.editor.color.as_deref(), Some("#e5484d"));

        fs::write(
            &path,
            r##"{"editor": {"color": "#e5484d", "favoriteColors": "#ff8800"}}"##,
        )
        .unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert!(loaded.editor.favorite_colors.is_empty());
        assert_eq!(loaded.editor.color.as_deref(), Some("#e5484d"));
    }

    #[test]
    fn at_most_8_favorite_colors_are_read() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let colors: Vec<String> = (0..12).map(|i| format!("#0000{i:02x}")).collect();
        let text = serde_json::json!({"editor": {"favoriteColors": colors}}).to_string();
        fs::write(&path, text).unwrap();
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.favorite_colors, colors[..MAX_FAVORITE_COLORS]);
    }

    #[test]
    fn the_editors_saves_keep_the_favorite_colors() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        store.set_favorite_colors(vec!["#ff8800".into()]).unwrap();

        let saved = store
            .set_editor_preferences(&EditorPreferences::default(), editor_preferences())
            .unwrap();
        assert_eq!(saved.favorite_colors, vec!["#ff8800"]);
        assert_eq!(saved.color, editor_preferences().color);
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.favorite_colors, vec!["#ff8800"]);
    }

    #[test]
    fn set_favorite_colors_replaces_the_whole_list() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path.clone(), defaults(&dir));
        store
            .set_editor_preferences(&EditorPreferences::default(), editor_preferences())
            .unwrap();
        store
            .set_backdrop_presets(vec![preset("p1", "House")])
            .unwrap();

        let kept = store
            .set_favorite_colors(vec!["#ff8800".into(), "#123ABC".into()])
            .unwrap();
        assert_eq!(kept, vec!["#ff8800", "#123abc"]);
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["editor"]["favoriteColors"][1], "#123abc");

        let kept = store.set_favorite_colors(vec!["#123abc".into()]).unwrap();
        assert_eq!(kept, vec!["#123abc"]);
        let loaded = load(&path, defaults(&dir)).unwrap();
        assert_eq!(loaded.editor.favorite_colors, vec!["#123abc"]);
        assert_eq!(loaded.editor.color, editor_preferences().color);
        assert_eq!(loaded.editor.backdrop_presets, vec![preset("p1", "House")]);

        assert!(store.set_favorite_colors(Vec::new()).unwrap().is_empty());
        let json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(json["editor"].get("favoriteColors"), None);
    }

    #[test]
    fn set_favorite_colors_keeps_at_most_8_distinct_hex_colours() {
        let dir = TempDir::new().unwrap();
        let path = settings_path(&dir);
        let mut store = open_store(path, defaults(&dir));
        let mut colors = vec![
            "not a colour".to_owned(),
            "#ggg000".to_owned(),
            "#ff8800".to_owned(),
            "#FF8800".to_owned(),
        ];
        colors.extend((0..12).map(|i| format!("#0000{i:02x}")));
        let kept = store.set_favorite_colors(colors).unwrap();
        assert_eq!(kept.len(), MAX_FAVORITE_COLORS);
        assert_eq!(kept[0], "#ff8800");
        assert_eq!(kept[1], "#000000");
    }
}
