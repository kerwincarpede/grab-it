use std::{
    fmt,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{Emitter, Manager, State};

use crate::rt::AppHandle;
use crate::{
    ai_cli,
    away::{Away, is_away},
    commands::{SettingsState, lock},
    library::{AiDescription, AiJob, LIBRARY_CHANGED_EVENT, LibraryError, LibraryState},
    settings::{AiProvider, AiSettings},
};

pub const CATEGORIES: [&str; 10] = [
    "code", "terminal", "browser", "chat", "document", "design", "error", "receipt", "photo",
    "other",
];
pub const FALLBACK_CATEGORY: &str = "other";
pub const AI_STATUS_EVENT: &str = "ai-status";

pub const AI_STALL_TIMEOUT: Duration = Duration::from_secs(300);
pub const TEST_TIMEOUT: Duration = Duration::from_secs(90);
pub const MAX_IMAGE_EDGE: u32 = 1568;
pub const KEY_RETRY_AFTER: Duration = Duration::from_secs(300);
const RETRY_AFTER: Duration = Duration::from_secs(60);

const MAX_OCR_CHARS: usize = 2000;
const MAX_TITLE_CHARS: usize = 200;
const MAX_TAGS: usize = 3;
const MAX_TAG_CHARS: usize = 20;
const MAX_TAG_WORDS: usize = 2;
const MAX_DESCRIPTION_CHARS: usize = 600;
const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;
const DESCRIPTION_MAX_TOKENS: u32 = 400;
const REASONING_MAX_TOKENS: u32 = 2048;
const REASONING_MAX_TOKENS_CAP: u32 = 8192;

fn raised_budget(budget: &Value) -> Option<u32> {
    let budget = u32::try_from(budget.as_u64()?).ok()?;
    let raised = budget
        .saturating_mul(2)
        .clamp(REASONING_MAX_TOKENS, REASONING_MAX_TOKENS_CAP);
    (raised > budget).then_some(raised)
}
const OPTIONAL_FIELDS: [&str; 3] = ["response_format", "max_tokens", "temperature"];

pub(crate) const SYSTEM_PROMPT: &str = "You describe screenshots for a personal screenshot library, so \
     they can be found again by searching. You reply with a single JSON object and nothing else.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiError {
    Image(String),
    Away(String),
    Response(String),
    Undrawn(String),
    Refused(String),
    Endpoint(String),
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Image(err) | Self::Away(err) => write!(f, "Could not read the capture: {err}"),
            Self::Response(err) => write!(f, "The model's answer could not be used: {err}"),
            Self::Undrawn(err) => write!(
                f,
                "Nothing was sent, because the capture could not be drawn with its edits: {err}"
            ),
            Self::Refused(err) | Self::Endpoint(err) => f.write_str(err),
        }
    }
}

impl std::error::Error for AiError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AiStatus {
    pub state: AiState,
    pub done: u32,
    pub total: u32,
    pub error: Option<String>,
    pub provider: AiProvider,
    pub current: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum AiState {
    Off,
    Idle,
    Working,
    Error,
}

impl AiStatus {
    fn new(
        state: AiState,
        counts: crate::library::AiCounts,
        error: Option<String>,
        provider: AiProvider,
        current: Option<i64>,
    ) -> Self {
        Self {
            state,
            done: counts.done,
            total: counts.total,
            error,
            provider,
            current,
        }
    }
}

pub fn agent(stall: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(crate::net::tls_config())
        .http_status_as_error(false)
        .timeout_resolve(Some(stall))
        .timeout_connect(Some(stall))
        .timeout_send_request(Some(stall))
        .timeout_send_body(Some(stall))
        .timeout_recv_response(Some(stall))
        .timeout_recv_body(Some(stall))
        .timeout_per_read(Some(stall))
        .timeout_per_write(Some(stall))
        .build()
        .new_agent()
}

fn on_this_computer(url: &str) -> bool {
    let Ok(uri) = url.parse::<ureq::http::Uri>() else {
        return false;
    };
    uri.host().is_some_and(|host| {
        let host = host
            .trim_matches(['[', ']'])
            .trim_end_matches('.')
            .to_ascii_lowercase();
        host == "localhost"
            || host.ends_with(".localhost")
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified())
    })
}

fn past_the_proxy<Any>(request: ureq::RequestBuilder<Any>, url: &str) -> ureq::RequestBuilder<Any> {
    if on_this_computer(url) {
        request.config().proxy(None).build()
    } else {
        request
    }
}

#[derive(Clone)]
pub struct Clients {
    pub http: ureq::Agent,
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub cli_timeout: Duration,
    pub reasoning: Arc<Mutex<Option<(String, String)>>>,
    pub wanted: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Clients {
    pub fn new(stall: Duration) -> Self {
        Self {
            http: agent(stall),
            claude: ai_cli::find_claude(),
            codex: ai_cli::find_codex(),
            cli_timeout: stall,
            reasoning: Arc::default(),
            wanted: Arc::new(|| true),
        }
    }

    pub fn while_unchanged(&mut self, app: &AppHandle, ai: &AiSettings) {
        let (app, ai) = (app.clone(), ai.clone());
        self.wanted = Arc::new(move || current_settings(&app) == ai);
    }

    fn claude(&self) -> Result<&Path, AiError> {
        self.claude.as_deref().ok_or_else(ai_cli::claude_missing)
    }

    fn codex(&self) -> Result<&Path, AiError> {
        self.codex.as_deref().ok_or_else(ai_cli::codex_missing)
    }
}

pub fn png_bytes(png: &Path) -> Result<Vec<u8>, AiError> {
    let image = crate::picture::open(png).map_err(|err| {
        if is_away(&err, png) {
            AiError::Away(err.to_string())
        } else {
            AiError::Image(err.to_string())
        }
    })?;
    fit_png(image)
}

pub fn fit_png(image: image::DynamicImage) -> Result<Vec<u8>, AiError> {
    encode_png(fit_image(image))
}

pub fn fit_image(image: image::DynamicImage) -> image::DynamicImage {
    if image.width().max(image.height()) > MAX_IMAGE_EDGE {
        image.resize(
            MAX_IMAGE_EDGE,
            MAX_IMAGE_EDGE,
            image::imageops::FilterType::Triangle,
        )
    } else {
        image
    }
}

pub fn encode_png(image: image::DynamicImage) -> Result<Vec<u8>, AiError> {
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgb8(image.into_rgb8())
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
        .map_err(|err| AiError::Image(err.to_string()))?;
    Ok(bytes)
}

pub(crate) fn truncate(text: &str, max: usize) -> String {
    let text = text.trim();
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

pub fn prompt(job: &AiJob) -> String {
    let mut prompt = format!(
        "Describe this screenshot. Reply with JSON only, in exactly this shape:\n\
         {{\"description\": \"...\", \"category\": \"...\", \"tags\": [\"...\"]}}\n\
         - description: one or two sentences on what the screenshot shows and what it is \
         about. Name the app, site, product, error or topic someone might search for.\n\
         - category: exactly one of {}.\n\
         - tags: up to {MAX_TAGS} lowercase single-word tags, most specific first, such as \
         the app, product, language or topic. No phrases, no generic words like \
         \"screenshot\".\n",
        CATEGORIES.join(", ")
    );
    let app = job
        .app
        .as_deref()
        .map(str::trim)
        .filter(|app| !app.is_empty());
    let title = job
        .window_title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty());
    let text = job
        .ocr_text
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    if app.is_some() || title.is_some() || text.is_some() {
        prompt.push_str("\nContext from the capture, which may be incomplete:\n");
    }
    if let Some(app) = app {
        prompt.push_str(&format!("App: {}\n", truncate(app, MAX_TITLE_CHARS)));
    }
    if let Some(title) = title {
        prompt.push_str(&format!(
            "Window title: {}\n",
            truncate(title, MAX_TITLE_CHARS)
        ));
    }
    if let Some(text) = text {
        prompt.push_str(&format!(
            "Text read from the image by OCR, which may have mistakes:\n\"\"\"\n{}\n\"\"\"\n",
            truncate(text, MAX_OCR_CHARS)
        ));
    }
    prompt
}

fn request_body(
    model: &str,
    system: &str,
    text: &str,
    image: Option<&str>,
    max_tokens: u32,
) -> Value {
    let mut content = Vec::new();
    if let Some(url) = image {
        content.push(json!({ "type": "image_url", "image_url": { "url": url } }));
    }
    content.push(json!({ "type": "text", "text": text }));
    json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": content },
        ],
        "stream": false,
        "temperature": 0.2,
        "max_tokens": max_tokens,
        "response_format": { "type": "json_object" },
    })
}

struct Failure {
    status: Option<u16>,
    message: String,
    detail: String,
}

impl Failure {
    fn answered(url: &str, status: u16, body: &str) -> Self {
        let detail = api_error_message(body);
        Self {
            status: Some(status),
            message: format!("{url} answered {status}: {detail}"),
            detail,
        }
    }
}

fn api_error_message(body: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let message = parsed.as_ref().and_then(|value| {
        let error = value.get("error").unwrap_or(value);
        error
            .get("message")
            .and_then(Value::as_str)
            .or_else(|| error.as_str())
            .or_else(|| value.get("detail").and_then(Value::as_str))
            .map(str::to_owned)
    });
    truncate(&message.unwrap_or_else(|| body.to_owned()), 300)
}

fn post(agent: &ureq::Agent, ai: &AiSettings, body: &Value) -> Result<String, Failure> {
    let url = format!("{}/chat/completions", ai.endpoint.trim_end_matches('/'));
    let mut request =
        past_the_proxy(agent.post(&url), &url).header("Content-Type", "application/json");
    if let Some(key) = ai.api_key.as_deref().filter(|key| !key.is_empty()) {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let failed = |err: ureq::Error| Failure {
        status: None,
        message: format!("could not reach {url}: {err}"),
        detail: String::new(),
    };
    let mut response = request.send(body.to_string()).map_err(failed)?;
    let status = response.status();
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_string()
        .map_err(failed)?;
    if !status.is_success() {
        return Err(Failure::answered(&url, status.as_u16(), &text));
    }
    Ok(text)
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

const THOUGHT_OUT: &str = "the model spent its whole reply budget thinking and sent no answer. \
     Choose a model without reasoning, or turn reasoning off in the server.";

fn thought_out(value: &Value) -> bool {
    let choice = value.pointer("/choices/0");
    let length = choice
        .and_then(|choice| choice.get("finish_reason"))
        .and_then(Value::as_str)
        == Some("length");
    let reasoned = ["reasoning_content", "reasoning"].iter().any(|field| {
        choice
            .and_then(|choice| choice.pointer(&format!("/message/{field}")))
            .and_then(Value::as_str)
            .is_some_and(|text| !text.trim().is_empty())
    });
    length || reasoned
}

fn reply_text(body: &str) -> Result<String, AiError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|err| AiError::Response(format!("not a chat completion: {err}")))?;
    let content = value
        .pointer("/choices/0/message/content")
        .ok_or_else(|| AiError::Response(format!("no reply in {}", truncate(body, 200))))?;
    let text: String = match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect(),
        _ => String::new(),
    };
    if text.trim().is_empty() {
        if thought_out(&value) {
            return Err(AiError::Response(THOUGHT_OUT.into()));
        }
        if !content.is_string() {
            return Err(AiError::Response("the reply was empty".into()));
        }
    }
    Ok(text)
}

fn complete(clients: &Clients, ai: &AiSettings, mut body: Value) -> Result<String, AiError> {
    let key = (ai.endpoint.clone(), ai.model.clone());
    let reasoning = |clients: &Clients| {
        clients
            .reasoning
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            == Some(&key)
    };
    let mut raised = false;
    if reasoning(clients)
        && let Some(budget) = body.get_mut("max_tokens")
        && let Some(larger) = raised_budget(budget)
    {
        *budget = Value::from(larger);
        raised = true;
    }
    let mut sent = false;
    loop {
        if sent && !(clients.wanted)() {
            return Err(AiError::Endpoint(
                "The AI settings changed before the provider answered. Try again.".into(),
            ));
        }
        sent = true;
        match post(&clients.http, ai, &body) {
            Ok(text) => match reply_text(&text) {
                Err(AiError::Response(message)) if message == THOUGHT_OUT => {
                    if raised {
                        return Err(AiError::Endpoint(capitalized(THOUGHT_OUT)));
                    }
                    let Some((budget, larger)) = body
                        .get_mut("max_tokens")
                        .and_then(|budget| raised_budget(budget).map(|larger| (budget, larger)))
                    else {
                        return Err(AiError::Response(message));
                    };
                    *budget = Value::from(larger);
                    raised = true;
                    *clients
                        .reasoning
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(key.clone());
                }
                reply => return reply,
            },
            Err(failure) if matches!(failure.status, Some(400..=499)) => {
                let lower = failure.message.to_lowercase();
                let refused = OPTIONAL_FIELDS.iter().find(|field| {
                    lower.contains(*field)
                        && body
                            .as_object()
                            .is_some_and(|object| object.contains_key(**field))
                });
                match (refused, body.as_object_mut()) {
                    (Some(field), Some(object)) => {
                        object.remove(*field);
                    }
                    _ => return Err(endpoint_error(&ai.model, failure)),
                }
            }
            Err(failure) => return Err(endpoint_error(&ai.model, failure)),
        }
    }
}

fn refuses_images(model: &str, detail: &str) -> bool {
    let mut lower = detail.to_lowercase();
    let model = model.trim().to_lowercase();
    if !model.is_empty() {
        lower = lower.replace(&model, "");
    }
    ["image", "vision", "multimodal", "multi-modal"]
        .iter()
        .any(|word| lower.contains(word))
}

pub(crate) fn blames_the_capture(detail: &str) -> bool {
    let lower = detail.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    says(&[
        "content policy",
        "content_policy",
        "content_filter",
        "usage policy",
        "safety",
        "moderation",
    ]) || (says(&["image"]) && says(&["too large", "too big", "exceed", "could not process"]))
}

fn endpoint_error(model: &str, failure: Failure) -> AiError {
    let message = failure.message;
    let blamed =
        !matches!(failure.status, None | Some(401 | 429)) && blames_the_capture(&failure.detail);
    let misfit = matches!(
        failure.status,
        Some(400 | 405..=407 | 409..=428 | 430..=500)
    ) && !refuses_images(model, &failure.detail);
    if blamed || misfit {
        return AiError::Refused(format!(
            "The provider did not accept the request. Details: {message}"
        ));
    }
    AiError::Endpoint(match failure.status {
        None => format!(
            "The server did not answer. Check that it is running and that the URL is right. Details: {message}"
        ),
        Some(401 | 403) => {
            format!("The server did not accept the API key. Check the key. Details: {message}")
        }
        Some(400 | 415 | 422 | 500) if refuses_images(model, &failure.detail) => {
            format!("{model} does not accept images. Choose a vision model. Details: {message}")
        }
        Some(_) => message,
    })
}

pub(crate) fn first_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, ch) in text[start..].char_indices() {
        if in_string {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..start + offset + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

fn clean_tag(tag: &str) -> String {
    let words: Vec<&str> = tag
        .trim()
        .trim_start_matches('#')
        .trim_matches(|ch: char| ch == '"' || ch == '\'' || ch == '.')
        .split_whitespace()
        .collect();
    if words.len() > MAX_TAG_WORDS {
        return String::new();
    }
    let tag = words.join("-").to_lowercase();
    if tag.chars().count() > MAX_TAG_CHARS {
        return String::new();
    }
    tag
}

pub fn parse_description(reply: &str) -> Result<AiDescription, AiError> {
    let object = first_object(reply)
        .ok_or_else(|| AiError::Response(format!("no JSON in {:?}", truncate(reply, 200))))?;
    let value: Value = serde_json::from_str(object)
        .map_err(|err| AiError::Response(format!("invalid JSON ({err}) in {object:?}")))?;
    let description = value
        .get("description")
        .and_then(Value::as_str)
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty())
        .ok_or_else(|| AiError::Response(format!("no description in {object:?}")))?;
    let category = value
        .get("category")
        .and_then(Value::as_str)
        .map(|category| category.trim().to_lowercase())
        .filter(|category| CATEGORIES.contains(&category.as_str()))
        .unwrap_or_else(|| FALLBACK_CATEGORY.to_owned());
    let raw_tags: Vec<String> = match value.get("tags") {
        Some(Value::Array(tags)) => tags
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        Some(Value::String(tags)) => tags.split(',').map(str::to_owned).collect(),
        _ => Vec::new(),
    };
    let mut tags: Vec<String> = Vec::new();
    for tag in raw_tags.iter().map(|tag| clean_tag(tag)) {
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
        if tags.len() == MAX_TAGS {
            break;
        }
    }
    Ok(AiDescription {
        description: truncate(&description, MAX_DESCRIPTION_CHARS),
        category,
        tags,
    })
}

pub struct Ask<'a> {
    pub system: &'a str,
    pub prompt: &'a str,
    pub png: &'a [u8],
    pub schema: &'a Value,
    pub max_tokens: u32,
}

pub fn ask(clients: &Clients, ai: &AiSettings, question: &Ask) -> Result<String, AiError> {
    match ai.provider() {
        AiProvider::Endpoint => {
            let url = format!(
                "data:image/png;base64,{}",
                BASE64_STANDARD.encode(question.png)
            );
            let body = request_body(
                &ai.model,
                question.system,
                question.prompt,
                Some(&url),
                question.max_tokens,
            );
            complete(clients, ai, body)
        }
        AiProvider::ClaudeCode => ai_cli::claude_reply(
            clients.claude()?,
            &ai.claude_model(),
            question.system,
            question.prompt,
            &BASE64_STANDARD.encode(question.png),
            clients.cli_timeout,
        ),
        AiProvider::Codex => ai_cli::codex_reply(
            clients.codex()?,
            ai.codex_model().as_deref(),
            question.system,
            question.prompt,
            question.png,
            question.schema,
            clients.cli_timeout,
        ),
    }
}

fn describe(
    clients: &Clients,
    ai: &AiSettings,
    job: &AiJob,
    png: &[u8],
) -> Result<AiDescription, AiError> {
    let reply = ask(
        clients,
        ai,
        &Ask {
            system: SYSTEM_PROMPT,
            prompt: &prompt(job),
            png,
            schema: &description_schema(),
            max_tokens: DESCRIPTION_MAX_TOKENS,
        },
    )?;
    parse_description(&reply)
}

pub fn description_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "description": { "type": "string" },
            "category": { "type": "string", "enum": CATEGORIES },
            "tags": { "type": "array", "items": { "type": "string" } },
        },
        "required": ["description", "category", "tags"],
        "additionalProperties": false,
    })
}

const TEST_PROMPT: &str = "This is a connection test. Reply with {\"ok\": true}.";

fn test_schema() -> Value {
    json!({
        "type": "object",
        "properties": { "ok": { "type": "boolean" } },
        "required": ["ok"],
        "additionalProperties": false,
    })
}

pub fn test_connection(clients: &Clients, ai: &AiSettings) -> Result<String, AiError> {
    let reply = ask(
        clients,
        ai,
        &Ask {
            system: SYSTEM_PROMPT,
            prompt: TEST_PROMPT,
            png: include_bytes!("../fixtures/connection-test.png"),
            schema: &test_schema(),
            max_tokens: DESCRIPTION_MAX_TOKENS,
        },
    )?;
    let answered = match ai.provider() {
        AiProvider::Endpoint => format!("{} at {} answered.", ai.model, ai.endpoint),
        AiProvider::ClaudeCode => {
            format!("{} ({}) answered.", ai_cli::CLAUDE_NAME, ai.claude_model())
        }
        AiProvider::Codex => match ai.codex_model() {
            Some(model) => format!("{} ({model}) answered.", ai_cli::CODEX_NAME),
            None => format!("{} answered.", ai_cli::CODEX_NAME),
        },
    };
    if reply.trim().is_empty() {
        return Err(AiError::Response("the model sent an empty reply".into()));
    }
    let answer = first_object(&reply).and_then(|object| serde_json::from_str::<Value>(object).ok());
    if answer.is_none_or(|answer| answer.get("ok").is_none()) {
        return Err(AiError::Response(format!(
            "it did not answer with the JSON asked for, so it may not follow instructions well enough. It said: {}",
            truncate(reply.trim(), 200)
        )));
    }
    Ok(answered)
}

fn is_embedding_model(id: &str) -> bool {
    let lower = id.to_lowercase();
    lower.contains("embed") || lower.contains("rerank")
}

pub const LIST_MODELS_TIMEOUT: Duration = Duration::from_secs(15);

pub fn list_models(
    agent: &ureq::Agent,
    endpoint: &str,
    api_key: Option<&str>,
) -> Result<Vec<String>, AiError> {
    let url = format!("{}/models", endpoint.trim().trim_end_matches('/'));
    let mut request = past_the_proxy(agent.get(&url), &url);
    if let Some(key) = api_key.map(str::trim).filter(|key| !key.is_empty()) {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let failed = |err: ureq::Error| {
        endpoint_error(
            "",
            Failure {
                status: None,
                message: format!("could not reach {url}: {err}"),
                detail: String::new(),
            },
        )
    };
    let mut response = request.call().map_err(failed)?;
    let status = response.status();
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_string()
        .map_err(failed)?;
    if !status.is_success() {
        return Err(endpoint_error(
            "",
            Failure::answered(&url, status.as_u16(), &text),
        ));
    }
    let value: Value = serde_json::from_str(&text)
        .map_err(|err| AiError::Response(format!("not a model list: {err}")))?;
    let mut models: Vec<String> = Vec::new();
    for id in value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|model| model.get("id").and_then(Value::as_str))
    {
        if !is_embedding_model(id) && !models.iter().any(|known| known == id) {
            models.push(id.to_owned());
        }
    }
    Ok(models)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Off,
    Empty,
    Described(i64),
    Failed(i64, String),
    SetAside(i64),
    Gone(i64),
    Away(i64),
    Stopped(String),
}

pub struct Drawn {
    pub image: image::DynamicImage,
    pub text: Option<String>,
}

pub struct Hooks<'a> {
    pub draw: &'a dyn Fn(i64) -> Result<Drawn, String>,
    pub unchanged: &'a dyn Fn() -> bool,
}

const REFUSALS_IN_A_ROW: usize = 3;

struct Refusal {
    id: i64,
    answered_since: bool,
}

#[derive(Default)]
pub struct Refusals {
    set_aside: Vec<Refusal>,
    in_a_row: usize,
}

impl Refusals {
    fn resume(&mut self) {
        self.in_a_row = 0;
    }

    fn answered(&mut self, id: i64) {
        self.in_a_row = 0;
        self.set_aside.retain(|refusal| refusal.id != id);
        for refusal in &mut self.set_aside {
            refusal.answered_since = true;
        }
    }

    fn refused(&mut self, id: i64) -> bool {
        if let Some(at) = self
            .set_aside
            .iter()
            .position(|refusal| refusal.id == id && refusal.answered_since)
        {
            self.set_aside.remove(at);
            return true;
        }
        self.in_a_row += 1;
        if !self.set_aside.iter().any(|refusal| refusal.id == id) {
            self.set_aside.push(Refusal {
                id,
                answered_since: false,
            });
        }
        false
    }

    fn next(
        &mut self,
        library: &LibraryState,
        away: &[i64],
    ) -> Result<Option<AiJob>, LibraryError> {
        let library = library.lock();
        let mut waiting = Vec::new();
        for refusal in std::mem::take(&mut self.set_aside) {
            if library.ai_waiting(refusal.id)? {
                waiting.push(refusal);
            }
        }
        self.set_aside = waiting;
        if self.in_a_row >= REFUSALS_IN_A_ROW {
            return Ok(None);
        }
        let refused = self.set_aside.iter().map(|refusal| refusal.id);
        let all: Vec<i64> = away.iter().copied().chain(refused).collect();
        if let Some(job) = library.next_for_ai_except(&all)? {
            return Ok(Some(job));
        }
        let unproven: Vec<i64> = self
            .set_aside
            .iter()
            .filter(|refusal| !refusal.answered_since && self.in_a_row > 0)
            .map(|refusal| refusal.id)
            .chain(away.iter().copied())
            .collect();
        library.next_for_ai_except(&unproven)
    }
}

fn edits_of(capture: &Path) -> Option<Option<i64>> {
    let sidecar = crate::capture::annotations_path(capture);
    match std::fs::symlink_metadata(&sidecar) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
        _ => Some(crate::library::modified_at(&sidecar)),
    }
}

fn as_edited(mut job: AiJob, hooks: &Hooks) -> Result<(AiJob, Vec<u8>), AiError> {
    if edits_of(&job.path).is_none() {
        let png = png_bytes(&job.path)?;
        return Ok((job, png));
    }
    let drawn = (hooks.draw)(job.id).map_err(|err| {
        let unreachable = std::fs::File::open(&job.path)
            .err()
            .is_some_and(|unread| is_away(&image::ImageError::IoError(unread), &job.path));
        if unreachable {
            AiError::Away(err)
        } else {
            AiError::Undrawn(err)
        }
    })?;
    job.ocr_text = drawn.text;
    job.window_title = None;
    Ok((job, fit_png(drawn.image)?))
}

#[cfg(test)]
pub fn step(
    library: &LibraryState,
    ai: &AiSettings,
    clients: &Clients,
    refusals: &mut Refusals,
    hooks: &Hooks,
    working: impl FnOnce(i64),
) -> Result<Step, LibraryError> {
    step_except(library, ai, clients, refusals, hooks, &[], working)
}

fn step_except(
    library: &LibraryState,
    ai: &AiSettings,
    clients: &Clients,
    refusals: &mut Refusals,
    hooks: &Hooks,
    away: &[i64],
    working: impl FnOnce(i64),
) -> Result<Step, LibraryError> {
    if !ai.describes() {
        return Ok(Step::Off);
    }
    let Some(job) = refusals.next(library, away)? else {
        return Ok(Step::Empty);
    };
    let (id, path) = (job.id, job.path.clone());
    working(id);
    let edits = edits_of(&path);
    let described = match as_edited(job, hooks) {
        Ok(_) if edits != edits_of(&path) || !(hooks.unchanged)() => return Ok(Step::Gone(id)),
        Ok((job, png)) => describe(clients, ai, &job, &png),
        Err(err) => Err(err),
    };
    let waiting = library.lock().ai_waiting(id)?;
    if !waiting {
        return Ok(Step::Gone(id));
    }
    let saved = match described {
        Ok(description) => {
            refusals.answered(id);
            library
                .lock()
                .set_ai_description(id, &description, &ai.model_label())
                .map(|()| Step::Described(id))
        }
        Err(_) if !(hooks.unchanged)() => return Ok(Step::Gone(id)),
        Err(AiError::Endpoint(message)) => return Ok(Step::Stopped(message)),
        Err(AiError::Away(_)) => return Ok(Step::Away(id)),
        Err(AiError::Refused(message)) if !refusals.refused(id) => {
            return Ok(match refusals.next(library, away)? {
                Some(_) => Step::SetAside(id),
                None => Step::Stopped(message),
            });
        }
        Err(err) => {
            eprintln!("Grab-it: could not describe {}: {err}", path.display());
            library.lock().mark_ai_failed(id).map(|()| {
                let name = path.file_name().unwrap_or(path.as_os_str());
                Step::Failed(id, format!("{}: {err}", name.to_string_lossy()))
            })
        }
    };
    match saved {
        Err(LibraryError::NotFound(id)) => Ok(Step::Gone(id)),
        other => other,
    }
}

pub fn skips_existing(before: &AiSettings, after: &AiSettings) -> bool {
    !before.describes() && after.describes() && after.new_captures_only
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wake {
    Kick,
    Retry,
}

pub struct AiQueue {
    wake: Mutex<Sender<Wake>>,
    status: Mutex<AiStatus>,
}

impl AiQueue {
    fn new(wake: Sender<Wake>) -> Self {
        Self {
            wake: Mutex::new(wake),
            status: Mutex::new(AiStatus::new(
                AiState::Off,
                Default::default(),
                None,
                AiProvider::Endpoint,
                None,
            )),
        }
    }

    pub fn status(&self) -> AiStatus {
        self.status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn send(&self, wake: Wake) {
        let _ = self
            .wake
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .send(wake);
    }
}

pub fn start(app: &AppHandle) {
    let (sender, receiver) = mpsc::channel();
    app.manage(AiQueue::new(sender));
    let app = app.clone();
    let spawned = thread::Builder::new()
        .name("grab-it-ai".into())
        .spawn(move || {
            run(&app, &receiver);
        });
    if let Err(err) = spawned {
        eprintln!("Grab-it: could not start describing captures: {err}");
    }
}

pub fn wake(app: &AppHandle) {
    if let Some(queue) = app.try_state::<AiQueue>() {
        queue.send(Wake::Kick);
    }
}

pub fn retry(app: &AppHandle) {
    if let Some(queue) = app.try_state::<AiQueue>() {
        queue.send(Wake::Retry);
    }
}

pub fn skip_found_captures(app: &AppHandle, ai: &AiSettings) {
    if let Some(library) = app.try_state::<LibraryState>() {
        library.skip_found(ai.describes() && ai.new_captures_only);
    }
}

pub fn settings_saved(app: &AppHandle, before: &AiSettings, after: &AiSettings) {
    skip_found_captures(app, after);
    if skips_existing(before, after)
        && let Some(library) = app.try_state::<LibraryState>()
        && let Err(err) = library.lock().skip_waiting_ai()
    {
        eprintln!("Grab-it: could not skip existing captures: {err}");
    }
    if before != after {
        retry(app);
    }
}

fn set_status(
    app: &AppHandle,
    state: AiState,
    provider: AiProvider,
    error: Option<String>,
    current: Option<i64>,
) {
    let Some(queue) = app.try_state::<AiQueue>() else {
        return;
    };
    let counts = app
        .state::<LibraryState>()
        .lock()
        .ai_counts()
        .unwrap_or_default();
    let status = AiStatus::new(state, counts, error, provider, current);
    {
        let mut current = queue
            .status
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *current == status {
            return;
        }
        *current = status.clone();
    }
    let _ = app.emit(AI_STATUS_EVENT, status);
}

fn wait(receiver: &Receiver<Wake>, until: Option<Instant>) -> bool {
    let woken = match until {
        Some(until) => receiver.recv_timeout(until.saturating_duration_since(Instant::now())),
        None => receiver.recv().map_err(RecvTimeoutError::from),
    };
    if woken == Err(RecvTimeoutError::Disconnected) {
        return false;
    }
    while receiver.try_recv().is_ok() {}
    true
}

fn wait_to_retry(receiver: &Receiver<Wake>) -> bool {
    let failed = Instant::now();
    loop {
        match receiver.recv() {
            Err(_) => return false,
            Ok(Wake::Retry) => break,
            Ok(Wake::Kick) if failed.elapsed() >= RETRY_AFTER => break,
            Ok(Wake::Kick) => {}
        }
    }
    while receiver.try_recv().is_ok() {}
    true
}

pub(crate) fn current_settings(app: &AppHandle) -> AiSettings {
    let read = || {
        lock(&app.state::<SettingsState>())
            .get()
            .preferences
            .ai
            .clone()
    };
    let ai = read();
    if !ai.enabled || ai.provider() != AiProvider::Endpoint || ai.api_key.is_some() {
        return ai;
    }
    crate::commands::retry_api_key(app, KEY_RETRY_AFTER);
    read()
}

fn run(app: &AppHandle, receiver: &Receiver<Wake>) {
    let mut clients = Clients {
        http: agent(AI_STALL_TIMEOUT),
        claude: None,
        codex: None,
        cli_timeout: AI_STALL_TIMEOUT,
        reasoning: Arc::default(),
        wanted: Arc::new(|| true),
    };
    let mut away = Away::default();
    let mut refusals = Refusals::default();
    let mut before: Option<AiSettings> = None;
    let mut skipped: Option<String> = None;
    let mut resumed = false;
    loop {
        let ai = current_settings(app);
        if before.as_ref().is_some_and(|before| *before != ai) {
            refusals = Refusals::default();
        }
        before = Some(ai.clone());
        let provider = ai.provider();
        if ai.describes() && provider == AiProvider::ClaudeCode {
            clients.claude = ai_cli::find_claude();
        }
        if ai.describes() && provider == AiProvider::Codex {
            clients.codex = ai_cli::find_codex();
        }
        clients.while_unchanged(app, &ai);
        let library = app.state::<LibraryState>();
        let hooks = Hooks {
            draw: &|id| crate::drawing::draw(app, id),
            unchanged: &|| current_settings(app) == ai,
        };
        let asleep = away.ids(Instant::now());
        let result = step_except(
            &library,
            &ai,
            &clients,
            &mut refusals,
            &hooks,
            asleep,
            |id| {
                set_status(app, AiState::Working, provider, None, Some(id));
            },
        );
        if matches!(result, Ok(Step::Described(_) | Step::Failed(..))) && resumed {
            skipped = None;
            resumed = false;
        }
        let keep_going = match result {
            Ok(Step::Described(_)) => {
                let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
                true
            }
            Ok(Step::Failed(_, message)) => {
                skipped = Some(message);
                let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
                true
            }
            Ok(Step::Gone(_) | Step::SetAside(_)) => true,
            Ok(Step::Away(id)) => {
                away.add(id, Instant::now());
                true
            }
            Ok(Step::Off) => {
                skipped = None;
                set_status(app, AiState::Off, provider, None, None);
                wait(receiver, None)
            }
            Ok(Step::Empty) => {
                set_status(app, AiState::Idle, provider, skipped.clone(), None);
                resumed = true;
                refusals.resume();
                wait(receiver, away.queue_is_empty())
            }
            Ok(Step::Stopped(message)) => {
                eprintln!("Grab-it: describing captures stopped: {message}");
                set_status(app, AiState::Error, provider, Some(message), None);
                refusals.resume();
                wait_to_retry(receiver)
            }
            Err(err) => {
                eprintln!("Grab-it: could not store a description: {err}");
                set_status(app, AiState::Idle, provider, None, None);
                wait(receiver, None)
            }
        };
        if !keep_going {
            return;
        }
    }
}

fn changed(app: &AppHandle) {
    let _ = app.emit(LIBRARY_CHANGED_EVENT, ());
    retry(app);
}

#[tauri::command]
#[specta::specta]
pub fn ai_status(queue: State<'_, AiQueue>) -> AiStatus {
    queue.status()
}

#[tauri::command(async)]
#[specta::specta]
pub fn ai_redescribe(id: i64, app: AppHandle) -> Result<(), String> {
    app.state::<LibraryState>()
        .lock()
        .requeue_ai(id)
        .map_err(|err| err.to_string())?;
    changed(&app);
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
pub fn ai_clear(id: i64, app: AppHandle) -> Result<(), String> {
    app.state::<LibraryState>()
        .lock()
        .clear_ai(id)
        .map_err(|err| err.to_string())?;
    changed(&app);
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
pub fn ai_redescribe_all(app: AppHandle) -> Result<(), String> {
    app.state::<LibraryState>()
        .lock()
        .requeue_all_ai()
        .map_err(|err| err.to_string())?;
    changed(&app);
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
pub fn ai_cancel(app: AppHandle) -> Result<(), String> {
    app.state::<LibraryState>()
        .lock()
        .cancel_waiting_ai()
        .map_err(|err| err.to_string())?;
    let provider = current_settings(&app).provider();
    set_status(&app, AiState::Idle, provider, None, None);
    changed(&app);
    Ok(())
}

#[tauri::command(async)]
#[specta::specta]
pub fn ai_test_connection(draft: AiSettings) -> Result<String, String> {
    let ai = AiSettings {
        enabled: true,
        ..draft
    }
    .validated()
    .map_err(|err| err.to_string())?;
    test_connection(&Clients::new(TEST_TIMEOUT), &ai).map_err(|err| err.to_string())
}

#[tauri::command(async)]
#[specta::specta]
pub fn ai_list_models(endpoint: String, api_key: Option<String>) -> Result<Vec<String>, String> {
    let lower = endpoint.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(format!(
            "The AI endpoint must start with http:// or https://, not `{}`.",
            endpoint.trim()
        ));
    }
    list_models(&agent(LIST_MODELS_TIMEOUT), &endpoint, api_key.as_deref())
        .map_err(|err| err.to_string())
}

#[tauri::command(async)]
#[specta::specta]
pub fn ai_capture_count(app: AppHandle, waiting: bool) -> Result<u32, String> {
    app.state::<LibraryState>()
        .lock()
        .ai_capture_count(waiting)
        .map_err(|err| err.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AiClis {
    pub claude_code: Option<PathBuf>,
    pub codex: Option<PathBuf>,
}

#[tauri::command(async)]
#[specta::specta]
pub fn ai_clis() -> AiClis {
    AiClis {
        claude_code: ai_cli::find_claude(),
        codex: ai_cli::find_codex(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        capture::{CaptureMode, Foreground, save_capture},
        library::{AI_DONE, AI_FAILED, AI_SKIPPED, AI_WAITING, Library},
        search::{MatchField, SearchQuery},
    };
    use chrono::{Local, TimeZone};
    use image::{Rgba, RgbaImage};
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        path::PathBuf,
        sync::Arc,
    };
    use tempfile::TempDir;

    #[test]
    fn plain_json_is_parsed() {
        let parsed = parse_description(
            r##"{"description": "A Rust  compiler error\nin main.rs.", "category": "error",
                "tags": ["Rust", "#compiler error", "rust", "  borrow   checker "]}"##,
        )
        .unwrap();
        assert_eq!(
            parsed,
            AiDescription {
                description: "A Rust compiler error in main.rs.".into(),
                category: "error".into(),
                tags: vec![
                    "rust".into(),
                    "compiler-error".into(),
                    "borrow-checker".into()
                ],
            }
        );
    }

    #[test]
    fn fenced_json_is_parsed() {
        let reply = "```json\n{\"description\": \"A pull request on GitHub.\", \
                     \"category\": \"Browser\", \"tags\": [\"github\"]}\n```";
        let parsed = parse_description(reply).unwrap();
        assert_eq!(parsed.description, "A pull request on GitHub.");
        assert_eq!(parsed.category, "browser");
        assert_eq!(parsed.tags, vec!["github"]);
    }

    #[test]
    fn chatty_replies_use_the_first_object() {
        let reply = "Sure! Here is the JSON you asked for:\n\
            {\"description\": \"A chat about {braces} and \\\"quotes\\\".\", \
             \"category\": \"chat\", \"tags\": \"slack, standup\"}\n\
            Let me know if you want more. {\"other\": 1}";
        let parsed = parse_description(reply).unwrap();
        assert_eq!(parsed.description, "A chat about {braces} and \"quotes\".");
        assert_eq!(parsed.category, "chat");
        assert_eq!(parsed.tags, vec!["slack", "standup"]);
    }

    #[test]
    fn an_unknown_or_missing_category_becomes_other() {
        for reply in [
            r#"{"description": "A cat.", "category": "animals", "tags": []}"#,
            r#"{"description": "A cat.", "category": 3}"#,
            r#"{"description": "A cat."}"#,
        ] {
            let parsed = parse_description(reply).unwrap();
            assert_eq!(parsed.category, "other", "{reply}");
            assert!(parsed.tags.is_empty());
        }
    }

    #[test]
    fn tags_are_capped_and_cleaned() {
        let parsed = parse_description(
            r#"{"description": "x", "category": "code",
                "tags": ["a", "", 5, "b", "c", "d", "e"]}"#,
        )
        .unwrap();
        assert_eq!(parsed.tags, vec!["a", "b", "c"]);
    }

    #[test]
    fn phrases_and_long_tags_are_dropped() {
        let parsed = parse_description(
            r#"{"description": "x",
                "tags": ["a tag that is a phrase", "supercalifragilisticexpialidocious",
                         "VS Code", "rust"]}"#,
        )
        .unwrap();
        assert_eq!(parsed.tags, vec!["vs-code", "rust"]);
    }

    #[test]
    fn replies_without_usable_json_are_response_errors() {
        for reply in [
            "I can't help with that.",
            "{\"description\": ",
            "{\"category\": \"code\"}",
            "{\"description\": \"   \"}",
            "{not json}",
        ] {
            assert!(
                matches!(parse_description(reply), Err(AiError::Response(_))),
                "{reply}"
            );
        }
    }

    #[test]
    fn the_prompt_carries_the_context_truncated() {
        let job = AiJob {
            id: 1,
            path: PathBuf::from("/x.png"),
            ocr_text: Some(format!("Invoice 42 {}", "word ".repeat(1000))),
            app: Some("firefox".into()),
            window_title: Some("Billing".into()),
        };
        let prompt = prompt(&job);
        assert!(prompt.contains("App: firefox"));
        assert!(prompt.contains("Window title: Billing"));
        assert!(prompt.contains("Invoice 42"));
        assert!(prompt.contains('…'));
        assert!(prompt.len() < 3000, "{}", prompt.len());
        for category in CATEGORIES {
            assert!(prompt.contains(category));
        }
        let bare = super::prompt(&AiJob {
            ocr_text: None,
            app: None,
            window_title: Some(" ".into()),
            ..job
        });
        assert!(!bare.contains("Context"));
    }

    #[test]
    fn large_captures_are_scaled_down() {
        let dir = TempDir::new().unwrap();
        let png = dir.path().join("big.png");
        RgbaImage::from_pixel(3200, 1000, Rgba([1, 2, 3, 255]))
            .save(&png)
            .unwrap();
        let bytes = png_bytes(&png).unwrap();
        let image = image::load_from_memory(&bytes).unwrap();
        assert_eq!((image.width(), image.height()), (MAX_IMAGE_EDGE, 490));
        assert!(matches!(
            png_bytes(&dir.path().join("missing.png")),
            Err(AiError::Away(_))
        ));
    }

    #[test]
    fn statuses_serialize_for_the_frontend() {
        let status = AiStatus {
            state: AiState::Working,
            done: 1,
            total: 3,
            error: None,
            provider: AiProvider::ClaudeCode,
            current: Some(7),
        };
        assert_eq!(
            serde_json::to_value(status).unwrap(),
            json!({
                "state": "working", "done": 1, "total": 3, "error": null, "provider": "claudeCode",
                "current": 7
            })
        );
        assert_eq!(serde_json::to_value(AiState::Off).unwrap(), json!("off"));
        assert_eq!(
            serde_json::to_value(AiState::Error).unwrap(),
            json!("error")
        );
    }

    #[test]
    fn turning_on_for_new_captures_only_skips_existing_ones() {
        let off = AiSettings::default();
        let on = AiSettings {
            enabled: true,
            ..AiSettings::default()
        };
        let on_for_all = AiSettings {
            new_captures_only: false,
            ..on.clone()
        };
        assert!(skips_existing(&off, &on));
        assert!(!skips_existing(&off, &on_for_all));
        assert!(!skips_existing(&on, &on));
        assert!(!skips_existing(&on_for_all, &on));
        assert!(!skips_existing(&on, &off));
    }

    #[derive(Debug, Clone)]
    pub(crate) struct Received {
        head: String,
        body: Value,
    }

    #[derive(Clone)]
    pub(crate) enum Reply {
        Json(u16, Value),
        Chat(String),
        Stall,
    }

    pub(crate) struct FakeServer {
        pub(crate) endpoint: String,
        received: Arc<Mutex<Vec<Received>>>,
        _thread: thread::JoinHandle<()>,
    }

    fn read_request(stream: &mut TcpStream) -> Option<Received> {
        let mut data = Vec::new();
        let mut buffer = [0; 8192];
        let head_end = loop {
            if let Some(end) = data.windows(4).position(|window| window == b"\r\n\r\n") {
                break end + 4;
            }
            let read = stream.read(&mut buffer).ok().filter(|&read| read > 0)?;
            data.extend_from_slice(&buffer[..read]);
        };
        let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
        let length: usize = head
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse().ok())?
            })
            .unwrap_or(0);
        while data.len() < head_end + length {
            let read = stream.read(&mut buffer).ok().filter(|&read| read > 0)?;
            data.extend_from_slice(&buffer[..read]);
        }
        let body =
            serde_json::from_slice(&data[head_end..head_end + length]).unwrap_or(Value::Null);
        Some(Received { head, body })
    }

    pub(crate) fn serve(replies: Vec<Reply>) -> FakeServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
        let received = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&received);
        let thread = thread::spawn(move || {
            for reply in replies {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let Some(request) = read_request(&mut stream) else {
                    continue;
                };
                log.lock().unwrap().push(request);
                let (status, body) = match reply {
                    Reply::Stall => {
                        thread::sleep(Duration::from_secs(3));
                        continue;
                    }
                    Reply::Json(status, body) => (status, body),
                    Reply::Chat(text) => (
                        200,
                        json!({ "choices": [{ "message": { "role": "assistant", "content": text } }] }),
                    ),
                };
                let body = body.to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.flush();
            }
        });
        FakeServer {
            endpoint,
            received,
            _thread: thread,
        }
    }

    impl FakeServer {
        pub(crate) fn requests(&self) -> Vec<Received> {
            self.received.lock().unwrap().clone()
        }
    }

    fn settings(server: &FakeServer) -> AiSettings {
        AiSettings {
            automatic_descriptions: None,
            enabled: true,
            provider: Some(AiProvider::Endpoint),
            endpoint: format!("{}/", server.endpoint),
            model: "test-vision".into(),
            claude_model: "haiku".into(),
            codex_model: String::new(),
            api_key: None,
            new_captures_only: false,
            tidy_text: true,
            notice_pending: false,
            api_key_storage: Default::default(),
        }
    }

    fn library_with_shot(dir: &Path, ocr: Option<&str>) -> (LibraryState, i64) {
        let image = RgbaImage::from_pixel(2000, 400, Rgba([240, 240, 240, 255]));
        let foreground = Foreground {
            app: Some("firefox".into()),
            window_title: Some("Billing".into()),
        };
        let when = Local.with_ymd_and_hms(2026, 3, 7, 9, 0, 0).unwrap();
        let png = save_capture(
            &crate::media::SaveDestination::flat(dir),
            &image,
            CaptureMode::Region,
            &foreground,
            None,
            when,
        )
        .unwrap()
        .path;
        let mut library = Library::open_in_memory().unwrap();
        let id = library.add_capture(&png).unwrap().id;
        match ocr {
            Some(text) => library.set_ocr_text(id, text).unwrap(),
            None => library.mark_ocr_failed(id).unwrap(),
        }
        (LibraryState::new(library), id)
    }

    fn fast() -> Clients {
        Clients {
            http: agent(Duration::from_millis(500)),
            claude: None,
            codex: None,
            cli_timeout: Duration::from_secs(10),
            reasoning: Arc::default(),
            wanted: Arc::new(|| true),
        }
    }

    const GOOD_REPLY: &str = "```json\n{\"description\": \"An unpaid invoice from Acme in a \
        billing page.\", \"category\": \"receipt\", \"tags\": [\"invoice\", \"Acme\", \
        \"billing\"]}\n```";

    #[test]
    fn a_capture_is_described_stored_and_searchable() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("Invoice 42 total due"));
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);
        let ai = AiSettings {
            api_key: Some("sk-secret".into()),
            ..settings(&server)
        };
        let mut worked = false;

        let step = step(&library, &ai, &fast(), |_| worked = true).unwrap();

        assert_eq!(step, Step::Described(id));
        assert!(worked);
        let guard = library.lock();
        let shot = guard.get(id).unwrap();
        assert_eq!(
            shot.ai_description.as_deref(),
            Some("An unpaid invoice from Acme in a billing page.")
        );
        assert_eq!(shot.ai_category.as_deref(), Some("receipt"));
        assert_eq!(shot.ai_tags, vec!["acme", "billing", "invoice"]);
        assert!(shot.tags.is_empty());
        assert_eq!(guard.ai_state(id).unwrap(), AI_DONE);
        assert_eq!(guard.ai_model(id).unwrap().as_deref(), Some("test-vision"));
        let counts = guard.ai_counts().unwrap();
        assert_eq!((counts.done, counts.total), (1, 1));

        let page = guard
            .search(
                &SearchQuery {
                    text: "unpaid".into(),
                    ..SearchQuery::default()
                },
                0,
                10,
            )
            .unwrap();
        assert_eq!(page.hits[0].field, Some(MatchField::Description));

        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        let Received { head, body } = &requests[0];
        assert!(head.starts_with("POST /v1/chat/completions "), "{head}");
        assert!(
            head.to_lowercase()
                .contains("authorization: bearer sk-secret"),
            "{head}"
        );
        assert_eq!(body["model"], "test-vision");
        assert_eq!(body["response_format"]["type"], "json_object");
        let content = body["messages"][1]["content"].as_array().unwrap();
        let image = content[0]["image_url"]["url"].as_str().unwrap();
        assert!(image.starts_with("data:image/png;base64,"));
        let sent = image::load_from_memory(
            &BASE64_STANDARD
                .decode(image.split_once(',').unwrap().1)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(sent.width(), MAX_IMAGE_EDGE);
        let text = content[1]["text"].as_str().unwrap();
        assert!(text.contains("Invoice 42 total due"));
        assert!(text.contains("App: firefox"));
        assert!(text.contains("Window title: Billing"));

        drop(guard);
        assert_eq!(step_again(&library, &ai), Step::Empty);
    }

    #[test]
    fn a_capture_waits_to_be_described_while_its_folder_is_away() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("Invoice 42"));
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);
        let ai = settings(&server);
        let path = library.lock().get(id).unwrap().path;
        let elsewhere = dir.path().join("elsewhere.png");

        std::fs::rename(&path, &elsewhere).unwrap();
        assert_eq!(step_again(&library, &ai), Step::Away(id));
        assert!(library.lock().ai_waiting(id).unwrap());
        assert_eq!(
            step_except(
                &library,
                &ai,
                &fast(),
                &mut Refusals::default(),
                &unedited(),
                &[id],
                |_| {}
            )
            .unwrap(),
            Step::Empty
        );

        std::fs::rename(&elsewhere, &path).unwrap();
        assert_eq!(step_again(&library, &ai), Step::Described(id));
        assert_eq!(server.requests().len(), 1);

        library.lock().requeue_ai(id).unwrap();
        std::fs::write(&path, b"not a picture").unwrap();
        assert!(matches!(step_again(&library, &ai), Step::Failed(failed, _) if failed == id));
    }

    fn unedited() -> Hooks<'static> {
        Hooks {
            draw: &|_| panic!("nothing was edited"),
            unchanged: &|| true,
        }
    }

    fn step(
        library: &LibraryState,
        ai: &AiSettings,
        clients: &Clients,
        working: impl FnOnce(i64),
    ) -> Result<Step, LibraryError> {
        super::step(
            library,
            ai,
            clients,
            &mut Refusals::default(),
            &unedited(),
            working,
        )
    }

    fn step_again(library: &LibraryState, ai: &AiSettings) -> Step {
        step(library, ai, &fast(), |_| {}).unwrap()
    }

    #[test]
    fn no_key_sends_no_authorization_and_failed_ocr_sends_no_text() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), None);
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);
        assert_eq!(
            step_again(&library, &settings(&server)),
            Step::Described(id)
        );
        let Received { head, body } = &server.requests()[0];
        assert!(!head.to_lowercase().contains("authorization"), "{head}");
        let text = body["messages"][1]["content"][1]["text"].as_str().unwrap();
        assert!(!text.contains("OCR"));
    }

    #[test]
    fn a_capture_waits_for_ocr_and_nothing_is_sent_while_off() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        library
            .lock()
            .connection()
            .execute("UPDATE shots SET ocr_state = 0 WHERE id = ?1", [id])
            .unwrap();
        let ai = AiSettings {
            enabled: true,
            endpoint: "http://127.0.0.1:9".into(),
            ..AiSettings::default()
        };
        assert_eq!(step_again(&library, &ai), Step::Empty);
        library.lock().set_ocr_text(id, "x").unwrap();
        let off = AiSettings {
            enabled: false,
            ..ai
        };
        assert_eq!(step_again(&library, &off), Step::Off);
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
    }

    #[test]
    fn switching_descriptions_off_leaves_waiting_captures_waiting() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let on = AiSettings {
            enabled: true,
            endpoint: "http://127.0.0.1:9".into(),
            ..AiSettings::default()
        };
        let off = AiSettings {
            automatic_descriptions: Some(false),
            ..on.clone()
        };
        assert!(!off.describes());
        assert_eq!(step_again(&library, &off), Step::Off);
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
        assert!(skips_existing(
            &off,
            &AiSettings {
                automatic_descriptions: Some(true),
                new_captures_only: true,
                ..off.clone()
            }
        ));
        assert!(on.describes());
    }

    #[test]
    fn the_capture_count_tells_waiting_captures_from_every_capture() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let guard = library.lock();
        assert_eq!(guard.ai_capture_count(true).unwrap(), 1);
        assert_eq!(guard.ai_capture_count(false).unwrap(), 1);
        for state in [AI_DONE, AI_SKIPPED] {
            guard
                .connection()
                .execute("UPDATE shots SET ai_state = ?1 WHERE id = ?2", [state, id])
                .unwrap();
            assert_eq!(guard.ai_capture_count(true).unwrap(), 0);
            assert_eq!(guard.ai_capture_count(false).unwrap(), 1);
        }
    }

    #[test]
    fn an_unusable_reply_fails_only_that_capture() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let server = serve(vec![Reply::Chat("Sorry, I cannot see images.".into())]);
        assert!(matches!(
            step_again(&library, &settings(&server)),
            Step::Failed(failed, _) if failed == id
        ));
        let guard = library.lock();
        assert_eq!(guard.ai_state(id).unwrap(), AI_FAILED);
        assert_eq!(guard.get(id).unwrap().ai_description, None);
        assert!(guard.next_for_ai().unwrap().is_none());
        let counts = guard.ai_counts().unwrap();
        assert_eq!((counts.done, counts.total), (1, 1));
    }

    #[test]
    fn an_endpoint_error_stops_the_queue_and_the_capture_waits() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let server = serve(vec![Reply::Json(
            404,
            json!({ "error": { "message": "model \"test-vision\" not found, try pulling it first" } }),
        )]);
        let Step::Stopped(message) = step_again(&library, &settings(&server)) else {
            panic!("the queue should stop");
        };
        assert!(message.contains("404"), "{message}");
        assert!(
            message.contains("not found, try pulling it first"),
            "{message}"
        );
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
    }

    fn add_shot(library: &LibraryState, dir: &Path, hour: u32, width: u32) -> i64 {
        let png = save_capture(
            &crate::media::SaveDestination::flat(dir),
            &RgbaImage::from_pixel(width, 40, Rgba([10, 20, 30, 255])),
            CaptureMode::Region,
            &Foreground::default(),
            None,
            Local.with_ymd_and_hms(2026, 3, 8, hour, 0, 0).unwrap(),
        )
        .unwrap()
        .path;
        let mut library = library.lock();
        let id = library.add_capture(&png).unwrap().id;
        library.mark_ocr_failed(id).unwrap();
        id
    }

    fn refusal(status: u16, message: &str) -> Reply {
        Reply::Json(status, json!({ "error": { "message": message } }))
    }

    fn steps(
        library: &LibraryState,
        ai: &AiSettings,
        refusals: &mut Refusals,
        count: usize,
    ) -> Vec<Step> {
        let hooks = Hooks {
            draw: &|_| panic!("nothing was edited"),
            unchanged: &|| true,
        };
        (0..count)
            .map(|_| super::step(library, ai, &fast(), refusals, &hooks, |_| {}).unwrap())
            .collect()
    }

    #[test]
    fn a_refused_capture_lets_the_others_through_and_is_given_up_after_a_second_try() {
        let dir = TempDir::new().unwrap();
        let (library, older) = library_with_shot(dir.path(), Some("x"));
        let refused = add_shot(&library, dir.path(), 9, 40);
        let server = serve(vec![
            refusal(413, "image is too large"),
            Reply::Chat(GOOD_REPLY.into()),
            refusal(413, "image is too large"),
        ]);
        let done = steps(&library, &settings(&server), &mut Refusals::default(), 4);
        assert_eq!(done[..2], [Step::SetAside(refused), Step::Described(older)]);
        let Step::Failed(id, message) = &done[2] else {
            panic!("{done:?}");
        };
        assert_eq!(*id, refused);
        assert!(message.contains("image is too large"), "{message}");
        assert!(!message.contains("does not accept images"), "{message}");
        assert_eq!(done[3], Step::Empty);
        assert_eq!(library.lock().ai_state(refused).unwrap(), AI_FAILED);
    }

    #[test]
    fn a_provider_that_refuses_everything_stops_the_queue_and_every_capture_waits() {
        let dir = TempDir::new().unwrap();
        let (library, oldest) = library_with_shot(dir.path(), Some("x"));
        let ids: Vec<i64> = (1..=4)
            .map(|hour| add_shot(&library, dir.path(), hour, 40))
            .collect();
        let server = serve((0..3).map(|_| refusal(500, "out of order")).collect());
        let mut refusals = Refusals::default();
        let done = steps(&library, &settings(&server), &mut refusals, 3);
        assert_eq!(done[..2], [Step::SetAside(ids[3]), Step::SetAside(ids[2])]);
        assert!(matches!(&done[2], Step::Stopped(why) if why.contains("out of order")));
        for id in ids.iter().chain([&oldest]) {
            assert_eq!(library.lock().ai_state(*id).unwrap(), AI_WAITING);
        }

        refusals.resume();
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);
        assert_eq!(
            steps(&library, &settings(&server), &mut refusals, 1),
            [Step::Described(ids[0])]
        );
    }

    #[test]
    fn a_refused_capture_on_its_own_waits_and_is_tried_again() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let server = serve(vec![
            refusal(400, "flagged by our content policy"),
            Reply::Chat(GOOD_REPLY.into()),
        ]);
        let mut refusals = Refusals::default();
        let done = steps(&library, &settings(&server), &mut refusals, 1);
        assert!(matches!(&done[0], Step::Stopped(why) if why.contains("content policy")));
        refusals.resume();
        assert_eq!(
            steps(&library, &settings(&server), &mut refusals, 1),
            [Step::Described(id)]
        );
    }

    #[test]
    fn what_concerns_the_provider_is_told_from_what_concerns_one_capture() {
        let refused = |status, detail: &str| {
            let body = json!({ "error": { "message": detail } }).to_string();
            let error = endpoint_error("test-vision", Failure::answered("u", status, &body));
            matches!(error, AiError::Refused(_))
        };
        for (status, detail) in [
            (400, "invalid request"),
            (400, "image exceeds 5 MB maximum"),
            (403, "your input was flagged by moderation"),
            (413, "request entity too large"),
            (500, "internal error"),
        ] {
            assert!(refused(status, detail), "{status} {detail}");
        }
        for (status, detail) in [
            (400, "this model does not support images"),
            (401, "bad key"),
            (402, "no credit"),
            (403, "forbidden"),
            (404, "no such model"),
            (429, "image quota exceeded"),
            (503, "overloaded"),
        ] {
            assert!(!refused(status, detail), "{status} {detail}");
        }
    }

    fn edit(library: &LibraryState, id: i64) -> PathBuf {
        let path = library.lock().get(id).unwrap().path;
        let sidecar = crate::capture::annotations_path(&path);
        std::fs::write(&sidecar, r#"{"version":1,"shapes":[]}"#).unwrap();
        sidecar
    }

    #[test]
    fn an_edited_capture_is_sent_as_drawn_with_only_the_text_still_in_it() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("card 4111 1111"));
        edit(&library, id);
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);
        let hooks = Hooks {
            draw: &|drawn| {
                assert_eq!(drawn, id);
                Ok(Drawn {
                    image: RgbaImage::from_pixel(30, 20, Rgba([1, 2, 3, 255])).into(),
                    text: Some("Pay now".into()),
                })
            },
            unchanged: &|| true,
        };
        let step = super::step(
            &library,
            &settings(&server),
            &fast(),
            &mut Refusals::default(),
            &hooks,
            |_| {},
        );
        assert_eq!(step.unwrap(), Step::Described(id));
        let body = &server.requests()[0].body;
        let url = body
            .pointer("/messages/1/content/0/image_url/url")
            .and_then(Value::as_str)
            .unwrap();
        let png = BASE64_STANDARD
            .decode(url.split(',').nth(1).unwrap())
            .unwrap();
        let sent = image::load_from_memory(&png).unwrap();
        assert_eq!((sent.width(), sent.height()), (30, 20));
        let text = body.to_string();
        assert!(text.contains("Pay now"), "{text}");
        assert!(!text.contains("4111") && !text.contains("Billing"));
    }

    #[test]
    fn nothing_is_sent_for_an_edited_capture_that_cannot_be_drawn() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("card 4111 1111"));
        edit(&library, id);
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);
        let hooks = Hooks {
            draw: &|_| Err("it took too long".into()),
            unchanged: &|| true,
        };
        let step = super::step(
            &library,
            &settings(&server),
            &fast(),
            &mut Refusals::default(),
            &hooks,
            |_| {},
        );
        let Ok(Step::Failed(_, message)) = step else {
            panic!("{step:?}");
        };
        assert!(message.contains("Nothing was sent"), "{message}");
        assert!(message.contains("it took too long"), "{message}");
        assert!(server.requests().is_empty());
    }

    #[test]
    fn nothing_is_sent_when_the_edits_or_settings_change_while_it_is_drawn() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let sidecar = edit(&library, id);
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);
        let drawn = || {
            Ok(Drawn {
                image: RgbaImage::new(3, 2).into(),
                text: None,
            })
        };
        let covered_meanwhile = |_| {
            std::fs::File::options()
                .write(true)
                .open(&sidecar)
                .unwrap()
                .set_modified(std::time::SystemTime::now() + Duration::from_secs(5))
                .unwrap();
            drawn()
        };
        let only_drawn = |_| drawn();
        for hooks in [
            Hooks {
                draw: &covered_meanwhile,
                unchanged: &|| true,
            },
            Hooks {
                draw: &only_drawn,
                unchanged: &|| false,
            },
        ] {
            let step = super::step(
                &library,
                &settings(&server),
                &fast(),
                &mut Refusals::default(),
                &hooks,
                |_| {},
            );
            assert_eq!(step.unwrap(), Step::Gone(id));
        }
        assert!(server.requests().is_empty());
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
    }

    #[test]
    fn an_unreachable_endpoint_stops_the_queue() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let ai = AiSettings {
            enabled: true,
            endpoint: format!("http://127.0.0.1:{port}/v1"),
            ..AiSettings::default()
        };
        assert!(matches!(step_again(&library, &ai), Step::Stopped(_)));
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
    }

    #[test]
    fn a_stalled_endpoint_times_out_and_the_capture_waits() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let server = serve(vec![Reply::Stall]);
        let started = Instant::now();
        let step = step(
            &library,
            &settings(&server),
            &Clients {
                http: agent(Duration::from_millis(300)),
                ..fast()
            },
            |_| {},
        )
        .unwrap();
        assert!(matches!(step, Step::Stopped(_)), "{step:?}");
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
    }

    #[test]
    fn a_refused_response_format_is_dropped_and_retried() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let server = serve(vec![
            Reply::Json(
                400,
                json!({ "error": "'response_format.type' must be 'json_schema'" }),
            ),
            Reply::Chat(GOOD_REPLY.into()),
        ]);
        assert_eq!(
            step_again(&library, &settings(&server)),
            Step::Described(id)
        );
        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].body.get("response_format").is_some());
        assert!(requests[1].body.get("response_format").is_none());
    }

    #[test]
    fn the_connection_test_reports_the_model_or_the_error() {
        let server = serve(vec![
            Reply::Chat("{\"ok\": true}".into()),
            Reply::Json(401, json!({ "error": { "message": "Incorrect API key" } })),
        ]);
        let ai = settings(&server);
        let message = test_connection(&fast(), &ai).unwrap();
        assert!(message.contains("test-vision"), "{message}");
        let err = test_connection(&fast(), &ai).unwrap_err();
        assert!(err.to_string().contains("Incorrect API key"), "{err}");
    }

    #[test]
    fn the_connection_test_says_what_to_fix() {
        let server = serve(vec![
            Reply::Json(
                401,
                json!({ "error": { "message": "No auth credentials found" } }),
            ),
            Reply::Json(
                400,
                json!({ "error": { "message": "Model does not support images. Please use a model that does." } }),
            ),
            Reply::Json(
                500,
                json!({ "error": "this model is missing data required for image input" }),
            ),
            Reply::Chat("Sure! The connection works.".into()),
        ]);
        let ai = settings(&server);
        let auth = test_connection(&fast(), &ai).unwrap_err().to_string();
        assert!(
            auth.starts_with("The server did not accept the API key."),
            "{auth}"
        );
        assert!(auth.contains("No auth credentials found"), "{auth}");
        for _ in 0..2 {
            let images = test_connection(&fast(), &ai).unwrap_err().to_string();
            assert!(
                images.starts_with("test-vision does not accept images."),
                "{images}"
            );
        }
        let answer = test_connection(&fast(), &ai).unwrap_err();
        assert!(matches!(answer, AiError::Response(_)), "{answer:?}");
        assert!(
            answer.to_string().contains("did not answer with the JSON"),
            "{answer}"
        );
        drop(server);
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let offline = AiSettings {
            endpoint: format!("http://127.0.0.1:{port}/v1"),
            ..ai
        };
        let down = test_connection(&fast(), &offline).unwrap_err().to_string();
        assert!(down.starts_with("The server did not answer."), "{down}");
    }

    #[test]
    fn a_vision_model_that_is_missing_or_busy_is_not_said_to_refuse_images() {
        let server = serve(vec![
            Reply::Json(
                404,
                json!({ "error": { "message": "model \"llama3.2-vision\" not found, try pulling it first" } }),
            ),
            Reply::Json(
                400,
                json!({ "error": "llama3.2-vision: the prompt is longer than the context length" }),
            ),
            Reply::Json(
                429,
                json!({ "error": { "message": "Rate limit exceeded for vision requests" } }),
            ),
        ]);
        let ai = AiSettings {
            model: "llama3.2-vision".into(),
            ..settings(&server)
        };
        for _ in 0..3 {
            let err = test_connection(&fast(), &ai).unwrap_err().to_string();
            assert!(!err.contains("does not accept images"), "{err}");
        }
    }

    fn thought_out_reply() -> Reply {
        Reply::Json(
            200,
            json!({ "choices": [{
                "finish_reason": "length",
                "message": { "role": "assistant", "content": "", "reasoning_content": "The user wants JSON. Let me think…" },
            }] }),
        )
    }

    #[test]
    fn a_reasoning_model_that_runs_out_of_tokens_is_asked_again_with_more() {
        let server = serve(vec![
            thought_out_reply(),
            Reply::Chat("{\"ok\": true}".into()),
        ]);
        let ai = settings(&server);
        test_connection(&fast(), &ai).unwrap();
        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].body["max_tokens"], DESCRIPTION_MAX_TOKENS);
        assert_eq!(requests[1].body["max_tokens"], REASONING_MAX_TOKENS);
    }

    #[test]
    fn a_budget_near_the_reasoning_one_is_doubled_up_to_a_cap() {
        let raise = |budget: u32| raised_budget(&Value::from(budget));
        assert_eq!(raise(DESCRIPTION_MAX_TOKENS), Some(REASONING_MAX_TOKENS));
        assert_eq!(raise(20), Some(REASONING_MAX_TOKENS));
        assert_eq!(raise(2000), Some(4000));
        assert_eq!(raise(5000), Some(REASONING_MAX_TOKENS_CAP));
        assert_eq!(raise(REASONING_MAX_TOKENS_CAP), None);
        assert_eq!(raised_budget(&Value::from("lots")), None);

        let server = serve(vec![
            thought_out_reply(),
            Reply::Chat("{\"ok\": true}".into()),
            Reply::Chat("{\"ok\": true}".into()),
        ]);
        let clients = fast();
        let ai = settings(&server);
        let ask_big = || {
            ask(
                &clients,
                &ai,
                &Ask {
                    system: SYSTEM_PROMPT,
                    prompt: TEST_PROMPT,
                    png: include_bytes!("../fixtures/connection-test.png"),
                    schema: &test_schema(),
                    max_tokens: 2000,
                },
            )
        };
        ask_big().unwrap();
        ask_big().unwrap();
        let budgets: Vec<Value> = server
            .requests()
            .iter()
            .map(|request| request.body["max_tokens"].clone())
            .collect();
        assert_eq!(
            budgets,
            [Value::from(2000), Value::from(4000), Value::from(4000)]
        );
    }

    #[test]
    fn a_provider_on_this_computer_is_reached_past_the_proxy() {
        let proxied = ureq::Agent::config_builder()
            .proxy(Some(ureq::Proxy::new("http://127.0.0.1:1").unwrap()))
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .new_agent();
        let server = serve(vec![
            Reply::Chat("{\"ok\": true}".into()),
            Reply::Chat("{\"ok\": true}".into()),
        ]);
        let ai = settings(&server);
        let _ = list_models(&proxied, &ai.endpoint, None);
        let clients = Clients {
            http: proxied,
            ..fast()
        };
        test_connection(&clients, &ai).unwrap();
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn only_this_computers_own_addresses_skip_the_proxy() {
        for url in [
            "http://localhost:11434/v1",
            "http://LOCALHOST/v1",
            "http://ollama.localhost:1/v1",
            "http://127.0.0.2:80/v1",
            "http://[::1]:1234/v1",
        ] {
            assert!(on_this_computer(url), "{url}");
        }
        for url in [
            "https://api.openai.com/v1",
            "http://192.168.1.5:11434/v1",
            "http://localhost.example.com/v1",
            "not a url",
        ] {
            assert!(!on_this_computer(url), "{url}");
        }
    }

    #[test]
    fn a_capture_is_not_sent_again_once_ai_is_off() {
        let server = serve(vec![
            thought_out_reply(),
            Reply::Chat("{\"ok\": true}".into()),
        ]);
        let clients = Clients {
            wanted: Arc::new(|| false),
            ..fast()
        };
        let err = test_connection(&clients, &settings(&server)).unwrap_err();
        assert!(err.to_string().contains("settings changed"), "{err}");
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn a_reasoning_model_that_never_answers_says_so() {
        let server = serve(vec![thought_out_reply(), thought_out_reply()]);
        let err = test_connection(&fast(), &settings(&server)).unwrap_err();
        assert!(matches!(err, AiError::Endpoint(_)), "{err:?}");
        let message = err.to_string();
        assert!(
            message.starts_with("The model spent its whole reply budget thinking"),
            "{message}"
        );
        assert!(
            message.contains("turn reasoning off in the server"),
            "{message}"
        );
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn a_reasoning_model_that_never_answers_stops_the_queue() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let server = serve(vec![thought_out_reply(), thought_out_reply()]);
        let Step::Stopped(message) = step_again(&library, &settings(&server)) else {
            panic!("the queue should stop");
        };
        assert!(
            message.contains("Choose a model without reasoning"),
            "{message}"
        );
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
        assert_eq!(server.requests().len(), 2);
    }

    #[test]
    fn the_larger_budget_is_remembered_for_the_endpoint_and_model() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let job = library.lock().next_for_ai().unwrap().unwrap();
        assert_eq!(job.id, id);
        let server = serve(vec![
            thought_out_reply(),
            Reply::Chat(GOOD_REPLY.into()),
            Reply::Chat(GOOD_REPLY.into()),
            Reply::Chat(GOOD_REPLY.into()),
        ]);
        let clients = fast();
        let ai = settings(&server);
        let png = png_bytes(&job.path).unwrap();
        describe(&clients, &ai, &job, &png).unwrap();
        describe(&clients, &ai, &job, &png).unwrap();
        let other = AiSettings {
            model: "other-vision".into(),
            ..ai.clone()
        };
        describe(&clients, &other, &job, &png).unwrap();
        let budgets: Vec<Value> = server
            .requests()
            .iter()
            .map(|request| request.body["max_tokens"].clone())
            .collect();
        assert_eq!(
            budgets,
            [
                Value::from(DESCRIPTION_MAX_TOKENS),
                Value::from(REASONING_MAX_TOKENS),
                Value::from(REASONING_MAX_TOKENS),
                Value::from(DESCRIPTION_MAX_TOKENS),
            ]
        );
    }

    #[test]
    fn an_empty_reply_without_reasoning_is_not_blamed_on_thinking() {
        let server = serve(vec![Reply::Chat(String::new())]);
        let err = test_connection(&fast(), &settings(&server))
            .unwrap_err()
            .to_string();
        assert!(err.contains("empty reply"), "{err}");
        assert_eq!(server.requests().len(), 1);
    }

    #[test]
    fn an_endpoint_lists_its_models() {
        let server = serve(vec![
            Reply::Json(
                200,
                json!({ "object": "list", "data": [
                    { "id": "qwen3-vl:4b", "object": "model" },
                    { "id": "gemma3:4b", "object": "model" },
                    { "id": "text-embedding-nomic-embed-text-v1.5", "object": "model" },
                    { "id": "bge-reranker-v2-m3", "object": "model" },
                    { "id": "qwen3-vl:4b", "object": "model" },
                ] }),
            ),
            Reply::Json(401, json!({ "error": { "message": "Invalid API key" } })),
        ]);
        let agent = agent(Duration::from_secs(5));
        let models =
            list_models(&agent, &format!("{}/", server.endpoint), Some("sk-test")).unwrap();
        assert_eq!(models, ["qwen3-vl:4b", "gemma3:4b"]);
        let request = &server.requests()[0];
        assert!(
            request.head.starts_with("GET /v1/models "),
            "{}",
            request.head
        );
        assert!(request.head.contains("Bearer sk-test"), "{}", request.head);
        let err = list_models(&agent, &server.endpoint, None)
            .unwrap_err()
            .to_string();
        assert!(
            err.starts_with("The server did not accept the API key."),
            "{err}"
        );
    }

    #[test]
    fn redescribing_clearing_and_skipping_move_captures_through_the_queue() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);
        let ai = settings(&server);
        assert_eq!(step_again(&library, &ai), Step::Described(id));

        let mut guard = library.lock();
        guard.requeue_ai(id).unwrap();
        assert_eq!(guard.ai_state(id).unwrap(), AI_WAITING);
        assert!(guard.get(id).unwrap().ai_description.is_some());

        guard.clear_ai(id).unwrap();
        let shot = guard.get(id).unwrap();
        assert_eq!(
            (shot.ai_description, shot.ai_category, shot.ai_tags.len()),
            (None, None, 0)
        );
        assert_eq!(guard.ai_state(id).unwrap(), AI_SKIPPED);
        assert_eq!(guard.ai_model(id).unwrap(), None);
        assert!(guard.next_for_ai().unwrap().is_none());
        assert_eq!(guard.ai_counts().unwrap().total, 0);

        assert_eq!(guard.requeue_all_ai().unwrap(), 1);
        assert_eq!(guard.ai_state(id).unwrap(), AI_WAITING);
        assert_eq!(guard.skip_waiting_ai().unwrap(), 1);
        assert_eq!(guard.ai_state(id).unwrap(), AI_SKIPPED);
        assert!(matches!(
            guard.requeue_ai(id + 1),
            Err(LibraryError::NotFound(_))
        ));
        assert!(matches!(
            guard.clear_ai(id + 1),
            Err(LibraryError::NotFound(_))
        ));
    }

    #[test]
    fn cancelling_empties_the_queue_and_keeps_earlier_descriptions() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);
        assert_eq!(
            step_again(&library, &settings(&server)),
            Step::Described(id)
        );

        let mut guard = library.lock();
        assert!(!guard.get(id).unwrap().ai_waiting);
        guard.requeue_ai(id).unwrap();
        assert!(guard.get(id).unwrap().ai_waiting);
        assert_eq!(guard.cancel_waiting_ai().unwrap(), 1);
        assert_eq!(guard.ai_state(id).unwrap(), AI_DONE);
        let shot = guard.get(id).unwrap();
        assert!(!shot.ai_waiting);
        assert!(shot.ai_description.is_some());

        guard.clear_ai(id).unwrap();
        guard.requeue_ai(id).unwrap();
        assert_eq!(guard.cancel_waiting_ai().unwrap(), 1);
        assert_eq!(guard.ai_state(id).unwrap(), AI_SKIPPED);
        assert!(guard.next_for_ai().unwrap().is_none());
        assert_eq!(guard.cancel_waiting_ai().unwrap(), 0);
    }

    #[test]
    fn an_answer_that_arrives_after_cancelling_is_dropped() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let server = serve(vec![Reply::Chat(GOOD_REPLY.into())]);

        let step = step(&library, &settings(&server), &fast(), |working| {
            assert_eq!(working, id);
            library.lock().cancel_waiting_ai().unwrap();
        })
        .unwrap();

        assert_eq!(step, Step::Gone(id));
        let guard = library.lock();
        assert_eq!(guard.ai_state(id).unwrap(), AI_SKIPPED);
        assert_eq!(guard.get(id).unwrap().ai_description, None);
    }

    fn claude_settings() -> AiSettings {
        AiSettings {
            enabled: true,
            provider: Some(AiProvider::ClaudeCode),
            new_captures_only: false,
            ..AiSettings::default()
        }
    }

    #[cfg(unix)]
    #[test]
    fn claude_code_describes_a_capture_and_is_recorded_as_the_model() {
        use crate::ai_cli::tests::{recording_claude, success};
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("Invoice 42 total due"));
        let cli = TempDir::new().unwrap();
        let claude = recording_claude(cli.path(), &success(GOOD_REPLY), 0);
        let clients = Clients {
            claude: Some(claude),
            ..fast()
        };

        assert_eq!(
            step(&library, &claude_settings(), &clients, |_| {}).unwrap(),
            Step::Described(id)
        );

        let guard = library.lock();
        let shot = guard.get(id).unwrap();
        assert_eq!(shot.ai_category.as_deref(), Some("receipt"));
        assert_eq!(shot.ai_tags, vec!["acme", "billing", "invoice"]);
        assert_eq!(
            guard.ai_model(id).unwrap().as_deref(),
            Some("claude-code/haiku")
        );
        let stdin: Value = serde_json::from_str(
            &std::fs::read_to_string(cli.path().join("log").join("stdin")).unwrap(),
        )
        .unwrap();
        let content = &stdin["message"]["content"];
        let sent = image::load_from_memory(
            &BASE64_STANDARD
                .decode(content[0]["source"]["data"].as_str().unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(sent.width(), MAX_IMAGE_EDGE);
        let text = content[1]["text"].as_str().unwrap();
        assert!(text.contains("Invoice 42 total due"), "{text}");
        assert!(text.contains("App: firefox"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_claude_stops_the_queue_with_its_message() {
        use crate::ai_cli::tests::fake_claude;
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let cli = TempDir::new().unwrap();
        let result = json!({
            "type": "result", "subtype": "success", "is_error": true,
            "result": "Not logged in · Please run /login",
        });
        let claude = fake_claude(
            cli.path(),
            &format!("cat > /dev/null\nprintf '%s\\n' '{result}'\nexit 1"),
        );
        let clients = Clients {
            claude: Some(claude),
            ..fast()
        };
        let Step::Stopped(message) = step(&library, &claude_settings(), &clients, |_| {}).unwrap()
        else {
            panic!("the queue should stop");
        };
        assert!(message.contains("Please run /login"), "{message}");
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
    }

    #[test]
    fn a_missing_claude_stops_the_queue_and_the_capture_waits() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let mut worked = false;
        let Step::Stopped(message) =
            step(&library, &claude_settings(), &fast(), |_| worked = true).unwrap()
        else {
            panic!("the queue should stop");
        };
        assert!(worked);
        assert!(
            message.contains("Claude Code is not installed"),
            "{message}"
        );
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
        assert!(test_connection(&fast(), &claude_settings()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_connection_test_runs_claude_code() {
        use crate::ai_cli::tests::{recording_claude, success};
        let cli = TempDir::new().unwrap();
        let claude = recording_claude(cli.path(), &success("{\"ok\": true}"), 0);
        let clients = Clients {
            claude: Some(claude),
            ..fast()
        };
        let message = test_connection(&clients, &claude_settings()).unwrap();
        assert_eq!(message, "Claude Code (haiku) answered.");
        let stdin = std::fs::read_to_string(cli.path().join("log").join("stdin")).unwrap();
        assert!(stdin.contains("connection test"), "{stdin}");
    }

    fn codex_settings() -> AiSettings {
        AiSettings {
            enabled: true,
            provider: Some(AiProvider::Codex),
            new_captures_only: false,
            ..AiSettings::default()
        }
    }

    #[cfg(unix)]
    #[test]
    fn codex_describes_a_capture_and_is_recorded_as_the_model() {
        use crate::ai_cli::tests::recording_codex;
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("Invoice 42 total due"));
        let cli = TempDir::new().unwrap();
        let codex = recording_codex(cli.path(), Some(GOOD_REPLY), "", 0);
        let clients = Clients {
            codex: Some(codex),
            ..fast()
        };

        assert_eq!(
            step(&library, &codex_settings(), &clients, |_| {}).unwrap(),
            Step::Described(id)
        );

        let guard = library.lock();
        let shot = guard.get(id).unwrap();
        assert_eq!(shot.ai_category.as_deref(), Some("receipt"));
        assert_eq!(shot.ai_tags, vec!["acme", "billing", "invoice"]);
        assert_eq!(guard.ai_model(id).unwrap().as_deref(), Some("codex"));
        let log = cli.path().join("log");
        let sent = image::load_from_memory(&std::fs::read(log.join("image")).unwrap()).unwrap();
        assert_eq!(sent.width(), MAX_IMAGE_EDGE);
        let sent = std::fs::read_to_string(log.join("stdin")).unwrap();
        assert!(sent.contains("Invoice 42 total due"), "{sent}");
        assert!(sent.contains(SYSTEM_PROMPT), "{sent}");
        let schema: Value =
            serde_json::from_str(&std::fs::read_to_string(log.join("schema")).unwrap()).unwrap();
        assert_eq!(schema, description_schema());
    }

    #[test]
    fn the_description_schema_is_strict() {
        let schema = description_schema();
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema["required"],
            json!(["description", "category", "tags"])
        );
        assert_eq!(schema["properties"]["category"]["enum"], json!(CATEGORIES));
        let test = test_schema();
        assert_eq!(test["additionalProperties"], false);
        assert_eq!(test["required"], json!(["ok"]));
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_codex_stops_the_queue_with_its_message() {
        use crate::ai_cli::tests::recording_codex;
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let cli = TempDir::new().unwrap();
        let codex = recording_codex(cli.path(), None, "Not logged in. Run `codex login`.", 1);
        let clients = Clients {
            codex: Some(codex),
            ..fast()
        };
        let Step::Stopped(message) = step(&library, &codex_settings(), &clients, |_| {}).unwrap()
        else {
            panic!("the queue should stop");
        };
        assert!(message.contains("Run `codex login`"), "{message}");
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
    }

    #[test]
    fn a_missing_codex_stops_the_queue_and_the_capture_waits() {
        let dir = TempDir::new().unwrap();
        let (library, id) = library_with_shot(dir.path(), Some("x"));
        let Step::Stopped(message) = step(&library, &codex_settings(), &fast(), |_| {}).unwrap()
        else {
            panic!("the queue should stop");
        };
        assert!(message.contains("Codex is not installed"), "{message}");
        assert_eq!(library.lock().ai_state(id).unwrap(), AI_WAITING);
        assert!(test_connection(&fast(), &codex_settings()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_connection_test_runs_codex() {
        use crate::ai_cli::tests::recording_codex;
        let cli = TempDir::new().unwrap();
        let codex = recording_codex(cli.path(), Some("{\"ok\": true}"), "", 0);
        let clients = Clients {
            codex: Some(codex),
            ..fast()
        };
        let message = test_connection(&clients, &codex_settings()).unwrap();
        assert_eq!(message, "Codex answered.");
        let log = cli.path().join("log");
        let sent = std::fs::read_to_string(log.join("stdin")).unwrap();
        assert!(sent.contains("connection test"), "{sent}");
        let schema: Value =
            serde_json::from_str(&std::fs::read_to_string(log.join("schema")).unwrap()).unwrap();
        assert_eq!(schema, test_schema());
    }
}
