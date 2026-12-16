//! Layer 4 — AI reasoning (spec §10).
//!
//! Evaluates the overall mix and determines priorities. This layer is
//! **advisory and out-of-band**: an LLM is never in the critical audio
//! processing loop (spec §10). It receives a read-only snapshot of the
//! measurements and the deterministic recommendations already produced by
//! Layers 1–3, and may only:
//!
//!   * order/prioritise existing recommendation IDs,
//!   * explain why, in plain language,
//!   * say what to leave alone.
//!
//! It cannot invent a mixer parameter, a value, or a new adjustment: any ID not
//! present in the supplied snapshot is discarded, and every actual change still
//! goes through the safety controller (Layer 5). When no model is configured or
//! the call fails, a deterministic priority ordering is returned instead so the
//! pipeline works with no LLM at all.
//!
//! Transports: plain-HTTP OpenAI-compatible `/v1/chat/completions` (Ollama,
//! llama.cpp, vLLM on localhost/LAN) uses a built-in `TcpStream` client; `https`
//! endpoints use the `curl` binary with credentials passed on stdin, never in
//! argv. API keys come from an environment variable named in the config — the
//! config stores only the variable name, never the secret.

use brain::rules::Recommendation;
use brain::safety::{Param, Risk};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReasoningConfig {
    /// Master switch. Off by default: no outbound calls unless the operator opts in.
    pub enabled: bool,
    /// OpenAI-compatible chat-completions endpoint.
    pub endpoint: String,
    pub model: String,
    /// Name of the environment variable holding the bearer token.
    pub api_key_env: String,
    pub timeout_s: u64,
    /// Ask the server for JSON output (supported by Ollama/vLLM/OpenAI).
    pub json_mode: bool,
    /// Maximum number of priorities returned.
    pub max_priorities: usize,
    pub temperature: f32,
}

impl Default for ReasoningConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: "http://localhost:11434/v1/chat/completions".into(),
            model: "llama3.1:8b".into(),
            api_key_env: "MIXMASTER_LLM_KEY".into(),
            timeout_s: 45,
            json_mode: true,
            max_priorities: 5,
            temperature: 0.2,
        }
    }
}

impl ReasoningConfig {
    /// Resolve the API key from the configured environment variable.
    pub fn api_key(&self) -> Option<String> {
        std::env::var(&self.api_key_env).ok().filter(|k| !k.trim().is_empty())
    }
}

// ---------------------------------------------------------------------------
// Snapshot passed to the reasoning layer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CategorySnapshot {
    pub key: String,
    pub label: String,
    pub score: f32,
    pub findings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelContext {
    pub channel: u8,
    pub name: String,
    pub role: String,
    pub active: bool,
    pub rms_db: f32,
    pub peak_db: f32,
    pub clipping: bool,
    pub feedback_risk: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationContext {
    /// Stable ID for this snapshot ("rec-1", "rec-2", ...). The model may only
    /// reference these IDs — it never supplies parameter values.
    pub id: String,
    pub rule: String,
    pub title: String,
    pub channel: Option<u8>,
    /// Human-readable parameter description, e.g. "channel 3 EQ band 2 gain (dB)".
    pub param: String,
    pub from: f32,
    pub to: f32,
    pub reason: String,
    pub expected_effect: String,
    pub confidence: f32,
    pub risk: Risk,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomIssueContext {
    pub domain: String,
    pub severity: String,
    pub title: String,
    pub detail: String,
    pub measurement: String,
    pub recommendation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixContext {
    pub mode: String,
    pub overall_health: f32,
    pub health_categories: Vec<CategorySnapshot>,
    pub channels: Vec<ChannelContext>,
    pub recommendations: Vec<RecommendationContext>,
    /// Room/PA/mic-placement findings. These are advisory notes for the
    /// reasoning layer; room problems are not fixed with channel EQ.
    pub room_issues: Vec<RoomIssueContext>,
    pub notes: Vec<String>,
}

fn param_label(p: &Param) -> (String, Option<u8>) {
    match p {
        Param::FaderDb { channel } => (format!("channel {channel} fader (dB)"), Some(*channel)),
        Param::MasterDb => ("main LR fader (dB)".into(), None),
        Param::HpfHz { channel } => (format!("channel {channel} HPF corner (Hz)"), Some(*channel)),
        Param::EqGain { channel, band } => (format!("channel {channel} EQ band {} gain (dB)", band + 1), Some(*channel)),
        Param::EqFreq { channel, band } => (format!("channel {channel} EQ band {} frequency (Hz)", band + 1), Some(*channel)),
        Param::EqQ { channel, band } => (format!("channel {channel} EQ band {} Q", band + 1), Some(*channel)),
        Param::CompThreshold { channel } => (format!("channel {channel} compressor threshold (dB)"), Some(*channel)),
        Param::CompRatio { channel } => (format!("channel {channel} compressor ratio"), Some(*channel)),
        Param::GateThreshold { channel } => (format!("channel {channel} gate threshold (dB)"), Some(*channel)),
        Param::GateRange { channel } => (format!("channel {channel} gate range (dB)"), Some(*channel)),
        Param::DynGain { channel } => (format!("channel {channel} makeup gain (dB)"), Some(*channel)),
        Param::FxReturnDb { fx } => (format!("FX return {} fader (dB)", fx + 1), None),
        Param::SendDb { channel, bus } => (format!("channel {channel} send to bus {} (dB)", bus + 1), Some(*channel)),
        Param::BusFaderDb { bus } => (format!("bus {} fader (dB)", bus + 1), None),
    }
}

/// Build recommendation contexts from deterministic recommendations, assigning
/// stable IDs `rec-1..N`.
pub fn recommendation_contexts(recs: &[Recommendation]) -> Vec<RecommendationContext> {
    recs.iter()
        .enumerate()
        .map(|(i, r)| {
            let (label, channel) = param_label(&r.adjustment.param);
            RecommendationContext {
                id: format!("rec-{}", i + 1),
                rule: r.rule.clone(),
                title: r.title.clone(),
                channel,
                param: label,
                from: r.adjustment.from,
                to: r.adjustment.to,
                reason: r.adjustment.reason.clone(),
                expected_effect: r.adjustment.expected_effect.clone(),
                confidence: r.adjustment.confidence,
                risk: r.adjustment.risk,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Brief shape
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Priority {
    pub rank: u32,
    pub title: String,
    /// IDs from `MixContext.recommendations`. Never parameter values.
    pub recommendation_ids: Vec<String>,
    pub why: String,
    pub expected_impact: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Brief {
    pub summary: String,
    pub priorities: Vec<Priority>,
    pub leave_alone: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanSource {
    Deterministic,
    Llm,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PriorityPlan {
    pub source: PlanSource,
    pub model: String,
    pub brief: Brief,
    /// Set when an LLM call failed and the deterministic plan was used instead.
    pub error: Option<String>,
    pub candidates_evaluated: usize,
    /// IDs the model returned that do not exist in the snapshot (always dropped).
    pub dropped_unknown_ids: usize,
}

// ---------------------------------------------------------------------------
// Prompt
// ---------------------------------------------------------------------------

pub struct Prompt {
    pub system: String,
    pub user: String,
}

pub fn build_prompt(ctx: &MixContext) -> Prompt {
    let system = "You are Layer 4 (AI reasoning) of a live-sound mixing engine for a Behringer X32 console. \
You receive measured audio analysis, deterministic mixing rules and room diagnostics that were already computed. \
Your only job is to judge the OVERALL picture and decide what to do first. \
Rules you must obey: \
1. You are advisory only. Never output mixer parameter values or new adjustments. \
2. You may reference ONLY recommendation IDs that appear in the input `recommendations` array. \
3. If no recommendation is justified, return an empty priorities array and explain in leaveAlone why the mix should be left alone. \
4. Room acoustics, PA coverage and measurement-microphone placement problems are not fixed with channel EQ; respect the supplied roomIssues. \
5. Quote the measured numbers you relied on. \
Reply with a single strict JSON object and nothing else: \
{\"summary\": string, \"priorities\": [{\"title\": string, \"recommendationIds\": [string], \"why\": string, \"expectedImpact\": string}], \"leaveAlone\": [string]}";

    let user = format!(
        "Evaluate this mix snapshot and return the priority plan.\n\n{}",
        serde_json::to_string_pretty(ctx).unwrap_or_else(|_| "{}".into())
    );
    Prompt { system: system.to_string(), user }
}

// ---------------------------------------------------------------------------
// Parsing / validation of model output
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum ReasonError {
    #[error("no parseable JSON object in model reply")]
    NoJson,
    #[error("invalid model reply: {0}")]
    Invalid(String),
    #[error("transport error: {0}")]
    Transport(String),
    #[error("http status {status}: {body}")]
    Http { status: u16, body: String },
    #[error("missing environment variable {0} for API key")]
    MissingKey(String),
}

/// Extract the content of an OpenAI-compatible or Ollama chat response body.
pub fn extract_content(body: &str) -> Result<String, ReasonError> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| ReasonError::Invalid(format!("response is not JSON: {e}")))?;
    if let Some(content) = v.pointer("/choices/0/message/content").and_then(|c| c.as_str()) {
        return Ok(content.to_string());
    }
    if let Some(content) = v.pointer("/message/content").and_then(|c| c.as_str()) {
        return Ok(content.to_string());
    }
    if let Some(err) = v.get("error").and_then(|e| e.as_str()) {
        return Err(ReasonError::Invalid(format!("model server error: {err}")));
    }
    Err(ReasonError::Invalid("no choices[0].message.content in response".into()))
}

/// Parse and validate the model's JSON brief. Unknown recommendation IDs are
/// dropped (and counted); a priority with no known IDs is dropped; IDs are
/// deduplicated across priorities. Ranks are renumbered 1..N.
pub fn parse_brief(text: &str, valid_ids: &[String], max_priorities: usize) -> Result<(Brief, usize), ReasonError> {
    let json_text = extract_json_object(text).ok_or(ReasonError::NoJson)?;
    let v: serde_json::Value = serde_json::from_str(&json_text).map_err(|e| ReasonError::Invalid(e.to_string()))?;
    let summary = v
        .get("summary")
        .and_then(|s| s.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "No summary provided.".into());
    let mut dropped_unknown = 0usize;
    let mut seen: Vec<String> = Vec::new();
    let mut priorities = Vec::new();
    if let Some(arr) = v.get("priorities").and_then(|p| p.as_array()) {
        for p in arr {
            let mut ids = Vec::new();
            if let Some(raw_ids) = p.get("recommendationIds").or_else(|| p.get("recommendation_ids")).and_then(|x| x.as_array()) {
                for raw in raw_ids {
                    let Some(id) = raw.as_str() else { continue };
                    if !valid_ids.iter().any(|v| v == id) {
                        dropped_unknown += 1;
                    } else if !seen.iter().any(|s| s == id) && !ids.iter().any(|s| s == id) {
                        ids.push(id.to_string());
                        seen.push(id.to_string());
                    }
                }
            }
            if ids.is_empty() {
                continue;
            }
            let title = p.get("title").and_then(|t| t.as_str()).unwrap_or("Priority").trim().to_string();
            let why = p.get("why").and_then(|t| t.as_str()).unwrap_or("").trim().to_string();
            let expected_impact = p
                .get("expectedImpact")
                .or_else(|| p.get("expected_impact"))
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            priorities.push(Priority { rank: 0, title, recommendation_ids: ids, why, expected_impact });
        }
    }
    priorities.truncate(max_priorities.max(1));
    for (i, p) in priorities.iter_mut().enumerate() {
        p.rank = i as u32 + 1;
    }
    let mut leave_alone = Vec::new();
    if let Some(arr) = v.get("leaveAlone").or_else(|| v.get("leave_alone")).and_then(|x| x.as_array()) {
        for item in arr.iter().filter_map(|x| x.as_str()).take(12) {
            let t = item.trim();
            if !t.is_empty() {
                leave_alone.push(t.to_string());
            }
        }
    }
    Ok((Brief { summary, priorities, leave_alone }, dropped_unknown))
}

/// Find the first balanced JSON object in the reply, tolerating markdown fences
/// and stray prose around it.
fn extract_json_object(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let start = bytes.iter().position(|&b| b == b'{')?;
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (i, &b) in bytes.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(text[start..=i].to_string());
                }
            }
            _ => {}
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Deterministic fallback (Layer 4 without an LLM)
// ---------------------------------------------------------------------------

fn risk_weight(r: Risk) -> f32 {
    match r {
        Risk::High => 3.0,
        Risk::Medium => 2.0,
        Risk::Low => 1.0,
    }
}

/// Deterministic priority plan: high-risk, high-confidence findings first.
/// This is also the plan used whenever the LLM is disabled/unavailable.
pub fn deterministic_brief(ctx: &MixContext) -> Brief {
    let mut ranked: Vec<&RecommendationContext> = ctx.recommendations.iter().collect();
    ranked.sort_by(|a, b| {
        let sa = risk_weight(a.risk) + a.confidence;
        let sb = risk_weight(b.risk) + b.confidence;
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut priorities = Vec::new();
    for (i, r) in ranked.iter().take(5).enumerate() {
        priorities.push(Priority {
            rank: i as u32 + 1,
            title: r.title.clone(),
            recommendation_ids: vec![r.id.clone()],
            why: r.reason.clone(),
            expected_impact: r.expected_effect.clone(),
        });
    }
    let mut leave_alone = Vec::new();
    if ctx.recommendations.is_empty() {
        leave_alone.push("No recommendation is supported by the measurements — leave the mix alone.".into());
    }
    if ctx.overall_health >= 85.0 {
        leave_alone.push(format!("Overall mix health is {:.0}/100; avoid unnecessary changes.", ctx.overall_health));
    }
    for c in &ctx.channels {
        if !c.active {
            leave_alone.push(format!("Channel {} ({}) has no signal — nothing to adjust there.", c.channel, c.name));
        }
    }
    leave_alone.extend(ctx.notes.iter().cloned());
    leave_alone.truncate(12);
    let summary = if ctx.recommendations.is_empty() {
        format!(
            "Deterministic assessment: no changes recommended. Measured mix health is {:.0}/100 across {} channels; {} note(s).",
            ctx.overall_health,
            ctx.channels.len(),
            ctx.notes.len()
        )
    } else {
        format!(
            "Deterministic assessment: {} recommendation(s) ranked by risk and confidence. Measured mix health is {:.0}/100.",
            ctx.recommendations.len(),
            ctx.overall_health
        )
    };
    Brief { summary, priorities, leave_alone }
}

// ---------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------

pub trait ReasoningClient: Send + Sync {
    /// Send one chat completion request and return the raw HTTP response body.
    fn complete(&self, cfg: &ReasoningConfig, prompt: &Prompt) -> Result<String, ReasonError>;
}

/// Real HTTP client. `http://` uses a plain TCP socket; `https://` shells out to
/// `curl` with the Authorization header supplied on stdin (not in argv).
pub struct HttpClient;

fn request_body(cfg: &ReasoningConfig, prompt: &Prompt) -> String {
    let mut body = serde_json::json!({
        "model": cfg.model,
        "messages": [
            {"role": "system", "content": prompt.system},
            {"role": "user", "content": prompt.user}
        ],
        "temperature": cfg.temperature,
        "stream": false,
    });
    if cfg.json_mode {
        body["response_format"] = serde_json::json!({"type": "json_object"});
    }
    body.to_string()
}

fn auth_header(cfg: &ReasoningConfig) -> Result<Option<String>, ReasonError> {
    match cfg.api_key() {
        Some(k) => Ok(Some(format!("Authorization: Bearer {k}"))),
        None => {
            // Only required for endpoints that auth — local gateways usually don't.
            // If an env var name is set but the variable is missing, tell the caller.
            if std::env::var(&cfg.api_key_env).is_ok() {
                return Err(ReasonError::MissingKey(cfg.api_key_env.clone()));
            }
            Ok(None)
        }
    }
}

/// Build the raw HTTP/1.1 POST request for a plain-HTTP endpoint.
pub fn build_http_request(endpoint: &str, cfg: &ReasoningConfig, prompt: &Prompt) -> Result<(String, String, String), ReasonError> {
    let rest = endpoint
        .strip_prefix("http://")
        .ok_or_else(|| ReasonError::Transport(format!("not a plain http:// endpoint: {endpoint}")))?;
    let (host_port, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/v1/chat/completions"),
    };
    let host = host_port.split(':').next().unwrap_or(host_port).to_string();
    let body = request_body(cfg, prompt);
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\nUser-Agent: mixmaster-ai/0.1\r\n",
        body.len()
    );
    if let Some(h) = auth_header(cfg)? {
        req.push_str(&h);
        req.push_str("\r\n");
    }
    req.push_str("\r\n");
    Ok((host_port.to_string(), req, body))
}

impl ReasoningClient for HttpClient {
    fn complete(&self, cfg: &ReasoningConfig, prompt: &Prompt) -> Result<String, ReasonError> {
        let timeout = Duration::from_secs(cfg.timeout_s.max(1));
        if cfg.endpoint.starts_with("https://") {
            curl_post(cfg, prompt, timeout)
        } else {
            http_post_plain(cfg, prompt, timeout)
        }
    }
}

fn http_post_plain(cfg: &ReasoningConfig, prompt: &Prompt, timeout: Duration) -> Result<String, ReasonError> {
    let (host_port, req, body) = build_http_request(&cfg.endpoint, cfg, prompt)?;
    let target = if host_port.contains(':') { host_port } else { format!("{host_port}:80") };
    let mut stream = TcpStream::connect(&target).map_err(|e| ReasonError::Transport(format!("connect {target}: {e}")))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    stream
        .write_all(req.as_bytes())
        .and_then(|_| stream.write_all(body.as_bytes()))
        .map_err(|e| ReasonError::Transport(e.to_string()))?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).map_err(|e| ReasonError::Transport(e.to_string()))?;
    let text = String::from_utf8_lossy(&raw).to_string();
    let (status, resp_body) = parse_http_response(&text)?;
    if !(200..300).contains(&status) {
        return Err(ReasonError::Http { status, body: resp_body.chars().take(300).collect() });
    }
    Ok(resp_body)
}

/// Parse status line + headers + optional chunked/identity body.
pub fn parse_http_response(raw: &str) -> Result<(u16, String), ReasonError> {
    let (head, body) = raw.split_once("\r\n\r\n").ok_or_else(|| ReasonError::Transport("malformed HTTP response".into()))?;
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| ReasonError::Transport("no HTTP status line".into()))?;
    let chunked = head
        .lines()
        .any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked"));
    let body = if chunked { decode_chunked(body) } else { body.to_string() };
    Ok((status, body))
}

fn decode_chunked(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some((size_line, after)) = rest.split_once("\r\n") else { break };
        let size = usize::from_str_radix(size_line.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        let Some((chunk, after_chunk)) = after.split_at_checked(size) else { break };
        out.push_str(chunk);
        rest = after_chunk.strip_prefix("\r\n").unwrap_or(after_chunk);
    }
    out
}

fn curl_post(cfg: &ReasoningConfig, prompt: &Prompt, timeout: Duration) -> Result<String, ReasonError> {
    let body = request_body(cfg, prompt);
    // Bearer header goes in a 0600 temp config file passed with -K, never in argv.
    let conf_path = write_curl_config(cfg)?;
    let mut args: Vec<String> = vec!["-sS".into()];
    if let Some(p) = &conf_path {
        args.push("-K".into());
        args.push(p.to_string_lossy().into_owned());
    }
    args.extend([
        "--max-time".into(),
        timeout.as_secs().to_string(),
        "-X".into(),
        "POST".into(),
        "-H".into(),
        "Content-Type: application/json".into(),
        "-w".into(),
        "\n__STATUS__%{http_code}".into(),
        "--data-binary".into(),
        "@-".into(),
        cfg.endpoint.clone(),
    ]);
    let mut child = std::process::Command::new("curl")
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| ReasonError::Transport(format!("cannot run curl: {e}")))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(body.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| ReasonError::Transport(e.to_string()))?;
    if let Some(p) = conf_path {
        let _ = std::fs::remove_file(p);
    }
    if !out.status.success() {
        return Err(ReasonError::Transport(format!("curl failed: {}", String::from_utf8_lossy(&out.stderr))));
    }
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let (resp, status_str) = text.rsplit_once("\n__STATUS__").ok_or_else(|| ReasonError::Transport("curl status missing".into()))?;
    let status: u16 = status_str.trim().parse().unwrap_or(0);
    if !(200..300).contains(&status) {
        return Err(ReasonError::Http { status, body: resp.chars().take(300).collect() });
    }
    Ok(resp.to_string())
}

/// curl invocation with the bearer token in a 0600 temp config file — used for
/// `https` endpoints. Returns (config_file_path, should_delete_after).
pub fn write_curl_config(cfg: &ReasoningConfig) -> Result<Option<std::path::PathBuf>, ReasonError> {
    let Some(key) = cfg.api_key() else { return Ok(None) };
    let path = std::env::temp_dir().join(format!("mixmaster-curl-{}.conf", std::process::id()));
    let content = format!("header = \"Authorization: Bearer {}\"\n", key.replace('"', ""));
    std::fs::write(&path, content).map_err(|e| ReasonError::Transport(e.to_string()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(Some(path))
}

// ---------------------------------------------------------------------------
// Layer 4 entry point
// ---------------------------------------------------------------------------

/// Evaluate the mix and determine priorities. Uses the LLM when enabled and a
/// client is supplied; otherwise (or on any failure) returns the deterministic
/// plan. The LLM's choices are always validated against the snapshot IDs.
pub fn evaluate_mix(ctx: &MixContext, cfg: &ReasoningConfig, client: Option<&dyn ReasoningClient>) -> PriorityPlan {
    let deterministic = deterministic_brief(ctx);
    let valid_ids: Vec<String> = ctx.recommendations.iter().map(|r| r.id.clone()).collect();
    let fallback = |model: &str, error: Option<String>| PriorityPlan {
        source: PlanSource::Deterministic,
        model: model.to_string(),
        brief: deterministic.clone(),
        error,
        candidates_evaluated: valid_ids.len(),
        dropped_unknown_ids: 0,
    };
    if !cfg.enabled || valid_ids.is_empty() {
        return fallback("deterministic", None);
    }
    let Some(client) = client else {
        return fallback("deterministic", None);
    };
    let prompt = build_prompt(ctx);
    let started = Instant::now();
    match client.complete(cfg, &prompt) {
        Ok(body) => match extract_content(&body).and_then(|content| parse_brief(&content, &valid_ids, cfg.max_priorities)) {
            Ok((brief, dropped)) => {
                if brief.priorities.is_empty() {
                    let mut plan = fallback(&cfg.model, Some("model returned no usable priorities; deterministic plan used".into()));
                    plan.dropped_unknown_ids = dropped;
                    plan
                } else {
                    PriorityPlan {
                        source: PlanSource::Llm,
                        model: cfg.model.clone(),
                        brief,
                        error: None,
                        candidates_evaluated: valid_ids.len(),
                        dropped_unknown_ids: dropped,
                    }
                }
            }
            Err(e) => fallback(&cfg.model, Some(format!("{e} ({:?})", started.elapsed()))),
        },
        Err(e) => fallback(&cfg.model, Some(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain::rules::Recommendation;
    use brain::safety::Adjustment;

    fn adj(param: Param, from: f32, to: f32, risk: Risk, confidence: f32) -> Adjustment {
        Adjustment {
            param,
            from,
            to,
            reason: "measured peak -0.10 dBFS".into(),
            expected_effect: "lower peak below -3 dBFS".into(),
            confidence,
            risk,
        }
    }

    fn rec(title: &str, param: Param, from: f32, to: f32, risk: Risk, confidence: f32) -> Recommendation {
        Recommendation { rule: "test-rule".into(), title: title.into(), explanation: "because".into(), adjustment: adj(param, from, to, risk, confidence) }
    }

    fn context(recs: Vec<Recommendation>) -> MixContext {
        MixContext {
            mode: "Assisted".into(),
            overall_health: 62.0,
            health_categories: vec![CategorySnapshot { key: "headroom".into(), label: "Headroom".into(), score: 40.0, findings: vec!["peak -0.1 dBFS".into()] }],
            channels: vec![
                ChannelContext { channel: 1, name: "Kick".into(), role: "Kick".into(), active: true, rms_db: -18.0, peak_db: -8.0, clipping: false, feedback_risk: 0.0 },
                ChannelContext { channel: 2, name: "Spare".into(), role: "Unknown".into(), active: false, rms_db: -80.0, peak_db: -80.0, clipping: false, feedback_risk: 0.0 },
            ],
            recommendations: recommendation_contexts(&recs),
            room_issues: vec![],
            notes: vec![],
        }
    }

    fn two_recs() -> MixContext {
        context(vec![
            rec("Reduce vocal harshness", Param::EqGain { channel: 3, band: 2 }, 0.0, -3.0, Risk::Medium, 0.8),
            rec("Pull down clipped kick", Param::FaderDb { channel: 1 }, 0.0, -4.0, Risk::High, 0.95),
        ])
    }

    enum Mock {
        Ok(String),
        Err(&'static str),
    }

    struct MockClient(Mock);
    impl ReasoningClient for MockClient {
        fn complete(&self, _cfg: &ReasoningConfig, _p: &Prompt) -> Result<String, ReasonError> {
            match &self.0 {
                Mock::Ok(body) => Ok(body.clone()),
                Mock::Err(e) => Err(ReasonError::Transport(e.to_string())),
            }
        }
    }

    fn chat_body(content: &str) -> String {
        serde_json::json!({"choices":[{"message":{"role":"assistant","content":content}}]}).to_string()
    }

    #[test]
    fn deterministic_ranking_puts_high_risk_first() {
        let ctx = two_recs();
        let brief = deterministic_brief(&ctx);
        assert_eq!(brief.priorities.len(), 2);
        assert_eq!(brief.priorities[0].recommendation_ids, vec!["rec-2".to_string()]);
        assert_eq!(brief.priorities[1].recommendation_ids, vec!["rec-1".to_string()]);
        assert_eq!(brief.priorities[0].rank, 1);
        assert!(brief.leave_alone.iter().any(|s| s.contains("Channel 2")));
    }

    #[test]
    fn empty_mix_plan_says_leave_it_alone() {
        let ctx = context(vec![]);
        let plan = evaluate_mix(&ctx, &ReasoningConfig::default(), None);
        assert_eq!(plan.source, PlanSource::Deterministic);
        assert!(plan.brief.priorities.is_empty());
        assert!(plan.brief.leave_alone.iter().any(|s| s.contains("leave the mix alone")));
        assert_eq!(plan.candidates_evaluated, 0);
    }

    #[test]
    fn prompt_carries_measurements_and_only_recommendation_ids() {
        let ctx = two_recs();
        let p = build_prompt(&ctx);
        assert!(p.system.contains("advisory only"));
        assert!(p.user.contains("\"overallHealth\": 62.0"));
        assert!(p.user.contains("\"id\": \"rec-1\""));
        // The model gets parameter descriptions for context, but the safety
        // invariant is that it can only reference IDs.
        assert!(p.user.contains("channel 3 EQ band 3 gain (dB)"));
    }

    #[test]
    fn parse_brief_filters_unknown_ids_and_fenced_json() {
        let valid = vec!["rec-1".to_string(), "rec-2".to_string()];
        let text = "Here is the plan:\n```json\n{\n  \"summary\": \"Headroom first.\",\n  \"priorities\": [\n    {\"title\": \"Fix clip\", \"recommendationIds\": [\"rec-2\", \"rec-99\"], \"why\": \"peak -0.1 dBFS\", \"expectedImpact\": \"headroom\"},\n    {\"title\": \"Ghost\", \"recommendationIds\": [\"rec-404\"], \"why\": \"invented\", \"expectedImpact\": \"none\"},\n    {\"title\": \"Duplicate\", \"recommendationIds\": [\"rec-2\", \"rec-1\"], \"why\": \"d\", \"expectedImpact\": \"e\"}\n  ],\n  \"leaveAlone\": [\"Spare channel has no signal\"]\n}\n```";
        let (brief, dropped) = parse_brief(text, &valid, 5).unwrap();
        assert_eq!(dropped, 2);
        assert_eq!(brief.priorities.len(), 2);
        assert_eq!(brief.priorities[0].recommendation_ids, vec!["rec-2".to_string()]);
        assert_eq!(brief.priorities[0].rank, 1);
        assert_eq!(brief.priorities[1].recommendation_ids, vec!["rec-1".to_string()]);
        assert_eq!(brief.priorities[1].rank, 2);
        assert_eq!(brief.leave_alone, vec!["Spare channel has no signal".to_string()]);
    }

    #[test]
    fn parse_brief_rejects_garbage_and_drops_all_unknown() {
        assert!(matches!(parse_brief("I think the mix is fine!", &["rec-1".into()], 5), Err(ReasonError::NoJson)));
        let only_unknown = r#"{"summary":"x","priorities":[{"title":"t","recommendationIds":["nope"],"why":"w","expectedImpact":"e"}]}"#;
        let (brief, dropped) = parse_brief(only_unknown, &["rec-1".into()], 5).unwrap();
        assert!(brief.priorities.is_empty());
        assert_eq!(dropped, 1);
    }

    #[test]
    fn llm_plan_is_used_when_enabled_and_valid() {
        let ctx = two_recs();
        let content = r#"{"summary":"Kick is clipping; handle it first.","priorities":[{"title":"Protect headroom","recommendationIds":["rec-1"],"why":"vocal harshness at 2.5-5 kHz while health 62","expectedImpact":"smoother vocal"},{"title":"Then clip","recommendationIds":["rec-2"],"why":"peak -0.1 dBFS","expectedImpact":"clean kick"}],"leaveAlone":["The spare channel has no signal."]}"#;
        let client = MockClient(Mock::Ok(chat_body(content)));
        let cfg = ReasoningConfig { enabled: true, model: "test-model".into(), ..Default::default() };
        let plan = evaluate_mix(&ctx, &cfg, Some(&client));
        assert_eq!(plan.source, PlanSource::Llm);
        assert_eq!(plan.model, "test-model");
        assert!(plan.error.is_none());
        // The model chose vocal first even though deterministic ranks the clip first.
        assert_eq!(plan.brief.priorities[0].recommendation_ids, vec!["rec-1".to_string()]);
        assert_eq!(plan.brief.summary, "Kick is clipping; handle it first.");
    }

    #[test]
    fn llm_failure_falls_back_to_deterministic() {
        let ctx = two_recs();
        let client = MockClient(Mock::Err("connection refused"));
        let cfg = ReasoningConfig { enabled: true, model: "test-model".into(), ..Default::default() };
        let plan = evaluate_mix(&ctx, &cfg, Some(&client));
        assert_eq!(plan.source, PlanSource::Deterministic);
        assert!(plan.error.unwrap().contains("connection refused"));
        assert_eq!(plan.brief.priorities[0].recommendation_ids, vec!["rec-2".to_string()]);
    }

    #[test]
    fn disabled_config_never_calls_client() {
        struct PanicClient;
        impl ReasoningClient for PanicClient {
            fn complete(&self, _c: &ReasoningConfig, _p: &Prompt) -> Result<String, ReasonError> {
                panic!("client must not be called while disabled");
            }
        }
        let ctx = two_recs();
        let plan = evaluate_mix(&ctx, &ReasoningConfig::default(), Some(&PanicClient));
        assert_eq!(plan.source, PlanSource::Deterministic);
    }

    #[test]
    fn model_returning_only_unknown_ids_falls_back() {
        let ctx = two_recs();
        let content = r#"{"summary":"x","priorities":[{"title":"t","recommendationIds":["rec-999"],"why":"w","expectedImpact":"e"}]}"#;
        let client = MockClient(Mock::Ok(chat_body(content)));
        let cfg = ReasoningConfig { enabled: true, model: "m".into(), ..Default::default() };
        let plan = evaluate_mix(&ctx, &cfg, Some(&client));
        assert_eq!(plan.source, PlanSource::Deterministic);
        assert_eq!(plan.dropped_unknown_ids, 1);
    }

    #[test]
    fn plain_http_client_talks_to_a_real_local_socket() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let content = r#"{"summary":"Local model plan.","priorities":[{"title":"Clip","recommendationIds":["rec-2"],"why":"peak -0.1 dBFS","expectedImpact":"headroom"}],"leaveAlone":[]}"#;
        let body = chat_body(content);
        let body_for_server = body.clone();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let mut data = Vec::new();
            let mut buf = [0u8; 4096];
            let mut expected_len: Option<usize> = None;
            loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                if expected_len.is_none() {
                    if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&data[..pos]).to_string();
                        let len = headers
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        expected_len = Some(pos + 4 + len);
                    }
                }
                if let Some(t) = expected_len {
                    if data.len() >= t {
                        break;
                    }
                }
            }
            let req = String::from_utf8_lossy(&data).to_string();
            assert!(req.starts_with("POST /v1/chat/completions HTTP/1.1"), "request was {req}");
            assert!(req.contains("\"model\":\"local-test\""));
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body_for_server.len(),
                body_for_server
            );
            stream.write_all(resp.as_bytes()).unwrap();
        });

        let cfg = ReasoningConfig {
            enabled: true,
            endpoint: format!("http://{addr}/v1/chat/completions"),
            model: "local-test".into(),
            timeout_s: 5,
            ..Default::default()
        };
        let ctx = two_recs();
        let plan = evaluate_mix(&ctx, &cfg, Some(&HttpClient));
        server.join().unwrap();
        assert_eq!(plan.source, PlanSource::Llm, "error: {:?}", plan.error);
        assert_eq!(plan.brief.summary, "Local model plan.");
        assert_eq!(plan.brief.priorities[0].recommendation_ids, vec!["rec-2".to_string()]);
    }

    #[test]
    fn http_client_reports_status_errors() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            // Drain the full request (headers + body) so closing does not RST the client.
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let mut data = Vec::new();
            let mut buf = [0u8; 4096];
            let mut need: Option<usize> = None;
            loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                if need.is_none() {
                    if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&data[..pos]).to_string();
                        let len = headers
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
                            .unwrap_or(0);
                        need = Some(pos + 4 + len);
                    }
                }
                if let Some(t) = need {
                    if data.len() >= t {
                        break;
                    }
                }
            }
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 12\r\nConnection: close\r\n\r\nunauthorized");
        });
        let cfg = ReasoningConfig {
            enabled: true,
            endpoint: format!("http://{addr}/v1/chat/completions"),
            model: "m".into(),
            timeout_s: 5,
            ..Default::default()
        };
        let err = HttpClient.complete(&cfg, &build_prompt(&two_recs())).unwrap_err();
        assert!(matches!(err, ReasonError::Http { status: 401, .. }), "got {err:?}");
    }

    #[test]
    fn chunked_and_ollama_responses_parse() {
        let raw = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"a\":\r\n2\r\n1}\r\n0\r\n\r\n";
        let (status, body) = parse_http_response(raw).unwrap();
        assert_eq!(status, 200);
        assert_eq!(body, "{\"a\":1}");
        let ollama = serde_json::json!({"message":{"role":"assistant","content":"{}"}}).to_string();
        assert_eq!(extract_content(&ollama).unwrap(), "{}");
        assert!(extract_content("not json").is_err());
    }

    #[test]
    fn config_defaults_to_off_and_resolves_key_from_env_only() {
        let cfg = ReasoningConfig::default();
        assert!(!cfg.enabled);
        assert!(cfg.api_key_env.starts_with("MIXMASTER_"));
        // Config JSON must not carry a secret field.
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(!json.to_lowercase().contains("secret"));
        assert!(!json.contains("sk-"));
        let req = build_http_request("http://localhost:11434/v1/chat/completions", &cfg, &build_prompt(&two_recs())).unwrap();
        assert!(req.1.starts_with("POST /v1/chat/completions HTTP/1.1"));
        assert!(req.1.contains("Host: localhost"));
    }
}
