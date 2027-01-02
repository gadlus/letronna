//! A direct ACP v1 client. Antigravity owns inference and tools;
//! the host advertises no client tools and mediates permission requests.
use letronna_core::{cancel::Cancel, chat::Message};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, sync_channel},
    time::{Duration, Instant},
};

fn executable() -> PathBuf {
    // GUI launches on macOS need not inherit the interactive shell's PATH.
    if let Some(home) = std::env::home_dir() {
        let local = home.join(".local/bin/agy");
        if local.is_file() {
            return local;
        }
    }
    "agy".into()
}

pub(crate) fn is_installed() -> bool {
    let exe = executable();
    if exe.is_file() {
        return true;
    }
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| dir.join(&exe).is_file())
    })
}

pub(crate) fn login() -> Result<(), String> {
    if !is_installed() {
        return Err("Antigravity CLI (agy) is not installed.".to_owned());
    }
    let output = Command::new(executable())
        .arg("login")
        .output()
        .map_err(|e| format!("Could not run agy login: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            stdout.trim()
        } else {
            detail
        };
        return Err(if detail.is_empty() {
            format!("agy login exited with {}", output.status)
        } else {
            detail.to_owned()
        });
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuotaBucket {
    period: Option<String>,
    pub(crate) name: String,
    pub(crate) remaining_percent: u8,
    pub(crate) description: Option<String>,
    pub(crate) reset_time: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuotaGroup {
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) buckets: Vec<QuotaBucket>,
}

impl QuotaBucket {
    pub(crate) fn window(&self) -> letronna_core::providers::usage::Window {
        let name = self.name.trim_end_matches(" Limit Remaining");
        let period = self.period.as_deref().unwrap_or(name).to_ascii_lowercase();
        let label = match period.replace([' ', '-', '_'], "").as_str() {
            "5h" | "5hour" | "5hours" | "fivehour" | "fivehours" => "5-hour",
            "weekly" => "Weekly",
            "daily" => "Daily",
            "monthly" => "Monthly",
            _ => name,
        };
        letronna_core::providers::usage::Window {
            label: label.into(),
            used_percent: 100.0 - f64::from(self.remaining_percent),
            resets_at: self.reset_time.as_deref()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .and_then(|at| at.timestamp().try_into().ok()),
        }
    }
}

pub(crate) fn parse_usage(raw: &str) -> Result<Vec<QuotaGroup>, String> {
    let value: Value =
        serde_json::from_str(raw.trim()).map_err(|e| format!("Invalid agy usage JSON: {e}"))?;
    if let Some(status) = value.get("status").and_then(Value::as_str)
        && status != "SUCCESS"
    {
        let detail = value
            .get("error")
            .or_else(|| value.get("message"))
            .and_then(Value::as_str)
            .unwrap_or(status);
        return Err(detail.to_owned());
    }
    let groups = value
        .pointer("/command/data/groups")
        .and_then(Value::as_array)
        .ok_or_else(|| "No quota data in agy usage output.".to_owned())?;
    Ok(groups
        .iter()
        .filter_map(|group| {
            let name = group.get("name")?.as_str()?.to_owned();
            let description = group
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let buckets = group
                .get("buckets")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|bucket| {
                            let name = bucket.get("name")?.as_str()?.to_owned();
                            let fraction = bucket.get("remaining_fraction")?.as_f64()?;
                            let remaining_percent =
                                (fraction * 100.0).round().clamp(0.0, 100.0) as u8;
                            let description = bucket
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            let reset_time = bucket
                                .get("reset_time")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            Some(QuotaBucket {
                                period: bucket["window"].as_str().map(str::to_owned),
                                name,
                                remaining_percent,
                                description,
                                reset_time,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            Some(QuotaGroup {
                name,
                description,
                buckets,
            })
        })
        .collect())
}

pub(crate) fn usage() -> Result<Vec<QuotaGroup>, String> {
    if !is_installed() {
        return Err("Antigravity CLI (agy) is not installed.".to_owned());
    }
    let output = Command::new(executable())
        .args(["usage", "--json"])
        .output()
        .map_err(|e| format!("Could not run agy usage: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        let detail = if detail.is_empty() {
            stdout.trim()
        } else {
            detail
        };
        return Err(if detail.is_empty() {
            format!("agy usage exited with {}", output.status)
        } else {
            detail.to_owned()
        });
    }
    parse_usage(&stdout)
}

struct Client {
    child: Child,
    input: ChildStdin,
    output: Receiver<Result<Value, String>>,
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Client {
    fn start(cwd: &Path, skip_permissions: bool) -> Result<Self, String> {
        let mut command = Command::new(executable());
        command.args(["acp", "--sandbox"]);
        if skip_permissions {
            command.arg("--dangerously-skip-permissions");
        }
        command
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // The child uses the user's agy configuration, not credentials injected
        // by Letronna. In particular no host provider keys are passed as args.
        Self::spawn(command)
    }

    fn spawn(mut command: Command) -> Result<Self, String> {
        let mut child = command.spawn().map_err(|e| {
            format!("Could not start Antigravity ACP. Install agy on PATH or in ~/.local/bin: {e}")
        })?;
        let input = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let (send, output) = sync_channel(64);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let parsed = line.map_err(|e| e.to_string()).and_then(|line| {
                    serde_json::from_str(&line).map_err(|e| format!("Invalid ACP response: {e}"))
                });
                let failed = parsed.is_err();
                if send.send(parsed).is_err() || failed {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            input,
            output,
        })
    }

    fn send(&mut self, message: Value) -> Result<(), String> {
        serde_json::to_writer(&mut self.input, &message).map_err(|e| e.to_string())?;
        self.input
            .write_all(b"\n")
            .and_then(|_| self.input.flush())
            .map_err(|e| e.to_string())
    }

    fn request(
        &mut self,
        request: Request<'_>,
        cancel: &Cancel,
        mut chunk: impl FnMut(&str),
        mut activity: impl FnMut(Activity),
        mut ask: impl FnMut(Permission, async_channel::Sender<Option<String>>),
    ) -> Result<Value, String> {
        let Request {
            id,
            method,
            params,
            session,
        } = request;
        if cancel.is_set() {
            return Err("Stopped".into());
        }
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let deadline = Instant::now()
            + if session.is_some() {
                Duration::from_secs(1800)
            } else {
                Duration::from_secs(60)
            };
        let mut stop_by = None;
        let mut pending: Vec<PendingPermission> = Vec::new();
        loop {
            if cancel.is_set() && stop_by.is_none() {
                let Some(session) = session else {
                    return Err("Stopped".into());
                };
                let _ = self.send(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}));
                stop_by = Some(Instant::now() + Duration::from_millis(750));
            }
            if stop_by.is_some_and(|by| Instant::now() >= by) {
                return Err("Stopped".into());
            }
            if Instant::now() >= deadline {
                return Err(format!("Antigravity ACP timed out in {method}"));
            }
            let mut at = 0;
            while at < pending.len() {
                let selected = match pending[at].answer.try_recv() {
                    Ok(answer) if !cancel.is_set() => answer,
                    Err(async_channel::TryRecvError::Empty) if !cancel.is_set() => {
                        at += 1;
                        continue;
                    }
                    _ => None,
                };
                let prompt = pending.remove(at);
                let selected = selected.filter(|id| {
                    !cancel.is_set() && prompt.options.iter().any(|option| &option.id == id)
                });
                self.send(permission_reply(&prompt.id, selected.as_deref()))?;
            }
            let message = match self.output.recv_timeout(Duration::from_millis(50)) {
                Ok(message) => message?,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!("Antigravity ACP disconnected during {method}"));
                }
            };
            if let (Some(method), Some(id)) = (message["method"].as_str(), message.get("id")) {
                if method == "session/request_permission" {
                    if !cancel.is_set()
                        && (id.is_string() || id.as_i64().is_some() || id.as_u64().is_some())
                        && !pending.iter().any(|prompt| &prompt.id == id)
                        && let Some(permission) = Permission::parse(&message["params"], session)
                    {
                        let (reply, answer) = async_channel::bounded(1);
                        pending.push(PendingPermission { id: id.clone(), options: permission.options.clone(), answer });
                        ask(permission, reply);
                    } else {
                        self.send(permission_reply(id, None))?;
                    }
                } else {
                    self.send(json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Client method not supported"}}))?;
                }
            } else if message.get("method").is_none() && message["id"] == id {
                if cancel.is_set() {
                    return Err("Stopped".into());
                }
                if let Some(result) = message.get("result") {
                    return Ok(result.clone());
                }
                let error = message["error"]["message"]
                    .as_str()
                    .unwrap_or("invalid response");
                let hint = if message["error"]["code"] == -32000 {
                    " If sign-in is needed, run agy acp --login in a terminal."
                } else {
                    ""
                };
                return Err(format!("Antigravity ACP {method}: {error}{hint}"));
            } else if !cancel.is_set() && message.get("id").is_none() {
                if let Some(text) = text_chunk(&message, session) {
                    chunk(text);
                } else if let Some(call) = Activity::parse(&message, session) {
                    activity(call);
                }
            }
        }
    }
}

struct Request<'a> {
    id: u64,
    method: &'a str,
    params: Value,
    session: Option<&'a str>,
}

#[derive(Clone)]
pub(crate) struct PermissionOption {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) name: String,
}

pub(crate) struct Permission {
    pub(crate) title: String,
    pub(crate) preview: String,
    pub(crate) options: Vec<PermissionOption>,
}

impl Permission {
    fn parse(params: &Value, session: Option<&str>) -> Option<Self> {
        if params["sessionId"].as_str()? != session? {
            return None;
        }
        let options = params["options"].as_array()?;
        if options.is_empty() || options.len() > 16 {
            return None;
        }
        let mut ids = std::collections::HashSet::new();
        let options = options.iter().map(|option| {
            let id = option["optionId"].as_str()?;
            let name = option["name"].as_str()?;
            let kind = option["kind"].as_str()?;
            (ids.insert(id) && !id.is_empty() && id.len() <= 256 && !name.trim().is_empty()
                && matches!(kind, "allow_once" | "allow_always" | "reject_once" | "reject_always"))
                .then(|| PermissionOption { id: id.into(), kind: kind.into(), name: clean_label(name) })
        }).collect::<Option<Vec<_>>>()?;
        let call = &params["toolCall"];
        call_id(call)?;
        let title = label(&call["title"]).unwrap_or_else(|| "Tool call".into());
        let kind = tool_kind(&call["kind"]).unwrap_or("other");
        let status = tool_status(&call["status"]).unwrap_or("pending");
        let preview = format!("{kind} · {status}");
        Some(Self { title, preview, options })
    }
}

fn clean_label(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(160).collect()
}

fn label(value: &Value) -> Option<String> {
    let text = clean_label(value.as_str()?);
    (!text.trim().is_empty()).then_some(text)
}

fn call_id(call: &Value) -> Option<&str> {
    let id = call["toolCallId"].as_str()?;
    (!id.is_empty() && id.len() <= 256 && !id.chars().any(char::is_control)).then_some(id)
}

fn tool_kind(value: &Value) -> Option<&str> {
    value.as_str().filter(|kind| matches!(*kind, "read" | "search" | "edit" | "delete" | "move" | "execute" | "think" | "fetch" | "switch_mode" | "other"))
}

fn tool_status(value: &Value) -> Option<&str> {
    value.as_str().filter(|status| matches!(*status, "pending" | "in_progress" | "completed" | "failed"))
}

pub(crate) struct Activity {
    pub(crate) id: String,
    pub(crate) title: Option<String>,
    pub(crate) status: Option<String>,
}

impl Activity {
    fn parse(message: &Value, session: Option<&str>) -> Option<Self> {
        let params = &message["params"];
        let update = &params["update"];
        if message["method"] != "session/update" || params["sessionId"].as_str()? != session?
            || !matches!(update["sessionUpdate"].as_str()?, "tool_call" | "tool_call_update") {
            return None;
        }
        Some(Self {
            id: call_id(update)?.into(),
            title: label(&update["title"]),
            status: tool_status(&update["status"]).map(str::to_owned),
        })
    }
}

struct PendingPermission {
    id: Value,
    options: Vec<PermissionOption>,
    answer: async_channel::Receiver<Option<String>>,
}

fn permission_reply(id: &Value, option: Option<&str>) -> Value {
    let outcome = match option {
        Some(option) => json!({"outcome":"selected","optionId":option}),
        None => json!({"outcome":"cancelled"}),
    };
    json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}})
}

fn text_chunk<'a>(message: &'a Value, session: Option<&str>) -> Option<&'a str> {
    let session = session?;
    let params = &message["params"];
    let update = &params["update"];
    (message["method"] == "session/update"
        && params["sessionId"] == session
        && update["sessionUpdate"] == "agent_message_chunk"
        && update["content"]["type"] == "text")
        .then(|| update["content"]["text"].as_str())
        .flatten()
}

// The GUI transcript provides text continuity across restarts, model swaps,
// edits and cancellations. Don't reload opaque agent state (which may no
// longer match the transcript), or send historical tool output or attachments.
pub(crate) fn prompt(messages: &[Message]) -> Result<Vec<Value>, String> {
    let (latest, history) = messages.split_last().ok_or("No ACP prompt was supplied.")?;
    if latest.role != "user" || (latest.content.trim().is_empty() && latest.images.is_empty()) {
        return Err("No ACP prompt was supplied.".into());
    }
    let mut turns = Vec::new();
    let mut size = 0;
    for old in history.iter().rev().filter(|m| {
        matches!(m.role.as_str(), "user" | "assistant") && !m.notice && !m.content.is_empty()
    }) {
        size += old.content.len();
        if size > 48_000 {
            break;
        }
        turns.push(json!({"role":old.role,"text":old.content}));
    }
    turns.reverse();
    let text = if turns.is_empty() {
        latest.content.clone()
    } else {
        format!("Earlier conversation for context (JSON):\n{}\n\nCurrent user message:\n{}", Value::Array(turns), latest.content)
    };
    let mut blocks = Vec::new();
    if !text.trim().is_empty() {
        blocks.push(json!({"type":"text","text":text}));
    }
    let mut encoded_size = 0;
    for path in &latest.images {
        let url = letronna_core::media::data_url(Path::new(path))
            .ok_or("Could not attach an image to Antigravity: unreadable, oversized, or unsupported format.")?;
        let (mime, data) = url.strip_prefix("data:").and_then(|url| url.split_once(";base64,"))
            .ok_or("Could not encode an Antigravity image attachment.")?;
        encoded_size += data.len();
        if encoded_size > 32 * 1024 * 1024 {
            return Err("Antigravity image attachments exceed the combined size limit.".into());
        }
        blocks.push(json!({"type":"image","mimeType":mime,"data":data}));
    }
    Ok(blocks)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AcpModel {
    pub(crate) id: String,
    pub(crate) name: String,
}

fn parse_models(created: &Value) -> Vec<AcpModel> {
    created["models"]["availableModels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let id = item["modelId"].as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let name = item["name"]
                .as_str()
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or(id);
            Some(AcpModel {
                id: id.to_owned(),
                name: name.to_owned(),
            })
        })
        .collect()
}

fn resolve_cwd(cwd: Option<&Path>) -> Result<PathBuf, String> {
    match cwd {
        Some(path) => path
            .canonicalize()
            .map_err(|e| format!("Could not open the ACP workspace: {e}")),
        None => std::env::temp_dir()
            .canonicalize()
            .map_err(|e| format!("Could not open the ACP temporary directory: {e}")),
    }
}

pub(crate) fn list_models(cwd: Option<&Path>) -> Result<Vec<AcpModel>, String> {
    let cwd = resolve_cwd(cwd)?;
    let cancel = Cancel::default();
    let mut client = Client::start(&cwd, false)?;
    let hello = client.request(
        Request {
            id: 1,
            method: "initialize",
            params: json!({"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"Letronna","version":env!("CARGO_PKG_VERSION")}}),
            session: None,
        },
        &cancel,
        |_| {},
        |_| {},
        |_, _| {},
    )?;
    if hello["protocolVersion"] != 1 {
        return Err("Antigravity did not negotiate ACP v1.".into());
    }
    let created = client.request(
        Request {
            id: 2,
            method: "session/new",
            params: json!({"cwd":cwd,"mcpServers":[]}),
            session: None,
        },
        &cancel,
        |_| {},
        |_| {},
        |_, _| {},
    )?;
    Ok(parse_models(&created))
}

pub(crate) fn bypass_option(permission: &Permission) -> Option<&str> {
    permission
        .options
        .iter()
        .find(|option| option.kind == "allow_once")
        .or_else(|| {
            permission
                .options
                .iter()
                .find(|option| option.kind == "allow_always")
        })
        .map(|option| option.id.as_str())
}

pub(crate) fn turn(
    cwd: Option<&Path>,
    model: Option<&str>,
    prompt: &[Value],
    skip_permissions: bool,
    cancel: &Cancel,
    chunk: impl FnMut(&str),
    activity: impl FnMut(Activity),
    ask: impl FnMut(Permission, async_channel::Sender<Option<String>>),
) -> Result<(), String> {
    if cancel.is_set() {
        return Err("Stopped".into());
    }
    let cwd = resolve_cwd(cwd)?;
    let mut client = Client::start(&cwd, skip_permissions)?;
    run(&mut client, &cwd, model, prompt, cancel, chunk, activity, ask)
}

fn run(
    client: &mut Client,
    cwd: &Path,
    model: Option<&str>,
    prompt: &[Value],
    cancel: &Cancel,
    chunk: impl FnMut(&str),
    activity: impl FnMut(Activity),
    ask: impl FnMut(Permission, async_channel::Sender<Option<String>>),
) -> Result<(), String> {
    let hello = client.request(Request { id: 1, method: "initialize", params: json!({"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"Letronna","version":env!("CARGO_PKG_VERSION")}}), session: None }, cancel, |_| {}, |_| {}, |_, _| {})?;
    if hello["protocolVersion"] != 1 {
        return Err("Antigravity did not negotiate ACP v1.".into());
    }
    if prompt.iter().any(|block| block["type"] == "image")
        && hello["agentCapabilities"]["promptCapabilities"]["image"] != true
    {
        return Err("This Antigravity ACP server does not accept image attachments.".into());
    }
    let created = client.request(
        Request {
            id: 2,
            method: "session/new",
            params: json!({"cwd":cwd,"mcpServers":[]}),
            session: None,
        },
        cancel,
        |_| {},
        |_| {},
        |_, _| {},
    )?;
    let session = created["sessionId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Antigravity ACP did not return a session ID.")?;
    let mut next_id = 3;
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        client.request(
            Request {
                id: next_id,
                method: "session/set_model",
                params: json!({"sessionId":session,"modelId":model}),
                session: Some(session),
            },
            cancel,
            |_| {},
            |_| {},
            |_, _| {},
        )?;
        next_id += 1;
    }
    let end = client.request(
        Request {
            id: next_id,
            method: "session/prompt",
            params: json!({"sessionId":session,"prompt":prompt}),
            session: Some(session),
        },
        cancel,
        chunk,
        activity,
        ask,
    )?;
    match end["stopReason"].as_str() {
        Some("end_turn" | "max_tokens" | "max_turn_requests") => Ok(()),
        Some("cancelled") => {
            cancel.set();
            Err("Stopped".into())
        }
        Some(reason) => Err(format!("Antigravity ACP stopped: {reason}")),
        None => Err("Antigravity ACP returned no stop reason.".into()),
    }
}

#[cfg(test)]
mod acp_tests {
    use super::*;

    #[test]
    fn context_uses_chat_text_not_tools_or_notices() {
        let message = |role: &str, content: &str| Message {
            role: role.into(),
            content: content.into(),
            ..Default::default()
        };
        let notice = Message {
            notice: true,
            ..message("user", "skip notice")
        };
        let text = prompt(&[
            message("user", "first"),
            message("assistant", "reply"),
            message("tool", "skip tool"),
            notice,
            message("user", "follow up"),
        ])
        .unwrap();
        let text = text[0]["text"].as_str().unwrap();
        assert!(text.contains("first") && text.contains("reply") && text.ends_with("follow up"));
        assert!(!text.contains("skip"));
        assert!(
            prompt(&[Message {
                images: vec!["photo.png".into()],
                ..message("user", "photo")
            }])
            .is_err()
        );
    }

    #[cfg(unix)]
    fn fake(script: &str) -> Client {
        let mut command = Command::new("/bin/sh");
        command
            .arg("-ec")
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        Client::spawn(command).unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn streams_own_session_and_denies_agent_client_requests() {
        let mut client = fake(
            r#"
            read -r req; case "$req" in *'"method":"initialize"'*) ;; *) exit 1;; esac
            echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
            read -r req; case "$req" in *'"method":"session/new"'*) ;; *) exit 1;; esac
            echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"one"}}'
            read -r req; case "$req" in *'"method":"session/prompt"'*'"sessionId":"one"'*) ;; *) exit 1;; esac
            echo '{"jsonrpc":"2.0","id":"perm","method":"session/request_permission","params":{"options":[{"optionId":"yes","kind":"allow_always"}]}}'
            read -r req; case "$req" in *'"id":"perm"'*'"outcome":"cancelled"'*) ;; *) exit 1;; esac
            echo '{"jsonrpc":"2.0","id":"fs","method":"fs/read_text_file"}'
            read -r req; case "$req" in *'"code":-32601'*) ;; *) exit 1;; esac
            case "$req" in *'"id":"fs"'*) ;; *) exit 1;; esac
            echo '{"method":"session/update","params":{"sessionId":"other","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"wrong"}}}}'
            echo '{"method":"session/update","params":{"sessionId":"one","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"right"}}}}'
            echo '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
        "#,
        );
        let mut text = String::new();
        run(
            &mut client,
            Path::new("/"),
            None,
            &[json!({"type":"text","text":"hello"})],
            &Cancel::default(),
            |s| text.push_str(s),
            |_| {},
            |_, _| panic!("unexpected permission request"),
        )
        .unwrap();
        assert_eq!(text, "right");
    }

    #[test]
    fn parses_available_models_from_session_new() {
        let created = json!({
            "sessionId": "s1",
            "models": {
                "availableModels": [
                    {"modelId": "gemini-helium-high", "name": "Gemini Helium (High)"},
                    {"modelId": "gemini-4-hydrogen-low"},
                    {"modelId": "   ", "name": "Empty"},
                    {"name": "Missing id"}
                ],
                "currentModelId": "gemini-helium-high"
            }
        });
        assert_eq!(
            parse_models(&created),
            vec![
                AcpModel {
                    id: "gemini-helium-high".into(),
                    name: "Gemini Helium (High)".into(),
                },
                AcpModel {
                    id: "gemini-4-hydrogen-low".into(),
                    name: "gemini-4-hydrogen-low".into(),
                },
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn sets_selected_model_before_prompting() {
        let mut client = fake(
            r#"
            read -r req; case "$req" in *'"method":"initialize"'*) ;; *) exit 1;; esac
            echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
            read -r req; case "$req" in *'"method":"session/new"'*) ;; *) exit 1;; esac
            echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"one"}}'
            read -r req; case "$req" in *'"method":"session/set_model"'*'"sessionId":"one"'*'"modelId":"gemini-4-hydrogen-low"'*) ;; *) exit 1;; esac
            echo '{"jsonrpc":"2.0","id":3,"result":{}}'
            read -r req; case "$req" in *'"id":4'*'"method":"session/prompt"'*'"sessionId":"one"'*) ;; *) exit 1;; esac
            echo '{"method":"session/update","params":{"sessionId":"one","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ok"}}}}'
            echo '{"jsonrpc":"2.0","id":4,"result":{"stopReason":"end_turn"}}'
        "#,
        );
        let mut text = String::new();
        run(
            &mut client,
            Path::new("/"),
            Some("gemini-4-hydrogen-low"),
            &[json!({"type":"text","text":"hello"})],
            &Cancel::default(),
            |s| text.push_str(s),
            |_| {},
            |_, _| panic!("unexpected permission request"),
        )
        .unwrap();
        assert_eq!(text, "ok");
    }

    #[cfg(unix)]
    #[test]
    fn permission_answers_preserve_ids_and_fail_closed() {
        for (choice, stop, expected) in [
            (Some("opaque / reject 7"), false, true),
            (Some("not-offered"), false, false),
            (None, false, false),
            (Some("opaque / reject 7"), true, false),
        ] {
            let mut client = fake(&format!(r#"
                read -r req
                echo '{{"jsonrpc":"2.0","id":"p","method":"session/request_permission","params":{{"sessionId":"one","toolCall":{{"toolCallId":"tool","title":"Example"}},"options":[{{"optionId":"opaque / reject 7","name":"Reject","kind":"reject_once"}}]}}}}'
                read -r req
                case "$req" in *'"method":"session/cancel"'*) read -r req;; esac
                case "$req" in *'{expected_outcome}'*) ;; *) exit 1;; esac
                echo '{{"jsonrpc":"2.0","id":3,"result":{{"stopReason":"end_turn"}}}}'
            "#, expected_outcome = if expected { "\"optionId\":\"opaque / reject 7\"" } else { "\"outcome\":\"cancelled\"" }));
            let cancel = Cancel::default();
            let mut shown = false;
            let result = client.request(
                Request { id: 3, method: "session/prompt", params: json!({}), session: Some("one") },
                &cancel,
                |_| {},
                |_| {},
                |permission, reply| {
                    shown = true;
                    assert_eq!(permission.options[0].id, "opaque / reject 7");
                    reply.try_send(choice.map(str::to_owned)).unwrap();
                    if stop { cancel.set(); }
                },
            );
            assert!(shown);
            if stop { assert_eq!(result.unwrap_err(), "Stopped"); } else { result.unwrap(); }
        }
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_notifies_agent_and_discards_late_chunks() {
        let mut client = fake(
            r#"
            read -r req
            echo '{"method":"session/update","params":{"sessionId":"one","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"partial"}}}}'
            read -r req; case "$req" in *'"method":"session/cancel"'*'"sessionId":"one"'*) ;; *) exit 1;; esac
            echo '{"method":"session/update","params":{"sessionId":"one","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"late"}}}}'
            echo '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"cancelled"}}'
        "#,
        );
        let cancel = Cancel::default();
        let mut text = String::new();
        let result = client.request(
            Request {
                id: 3,
                method: "session/prompt",
                params: json!({}),
                session: Some("one"),
            },
            &cancel,
            |s| {
                text.push_str(s);
                cancel.set();
            },
            |_| {},
            |_, _| panic!("unexpected permission request"),
        );
        assert_eq!(result.unwrap_err(), "Stopped");
        assert_eq!(text, "partial");
    }

    #[test]
    fn shows_all_reported_agy_windows() {
        let groups = parse_usage(r#"{"command":{"data":{"groups":[{"name":"Gemini","buckets":[
            {"name":"Short","window":"5_hours","remaining_fraction":0.75,"reset_time":"2027-01-01T00:00:00Z"},
            {"name":"Weekly Limit Remaining","remaining_fraction":0.25}
        ]}]}}}"#).unwrap();
        let buckets = &groups[0].buckets;
        assert_eq!(buckets[0].window().label, "5-hour");
        assert_eq!(buckets[0].window().left_percent(), 75.0);
        assert_eq!(buckets[0].window().resets_at, Some(1798761600));
        assert_eq!(buckets[1].window().label, "Weekly");
    }

    #[test]
    fn parses_agy_usage_json() {
        let raw = r#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","description":"Models within this group: Gemini Helium, Gemini Hydrogen","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","description":"You have used some of your weekly limit.","remaining_fraction":0.5864312,"reset_time":"2027-01-08T14:12:59Z"}]}]}}}"#;
        let groups = parse_usage(raw).expect("valid usage JSON");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].name, "Gemini Models");
        assert_eq!(groups[0].buckets.len(), 1);
        assert_eq!(groups[0].buckets[0].name, "Weekly Limit Remaining");
        assert_eq!(groups[0].buckets[0].remaining_percent, 59);
    }

    #[test]
    fn rejects_failed_agy_usage_status() {
        let raw = r#"{"status":"ERROR","error":"Not signed in"}"#;
        assert_eq!(parse_usage(raw).unwrap_err(), "Not signed in");
    }

    #[test]
    fn bypass_option_prefers_allow_once_then_allow_always() {
        let permission = Permission {
            title: "Run".into(),
            preview: "execute · pending".into(),
            options: vec![
                PermissionOption { id: "deny".into(), kind: "reject_once".into(), name: "Deny".into() },
                PermissionOption { id: "always".into(), kind: "allow_always".into(), name: "Always".into() },
                PermissionOption { id: "once".into(), kind: "allow_once".into(), name: "Allow".into() },
            ],
        };
        assert_eq!(bypass_option(&permission), Some("once"));

        let always_only = Permission {
            title: "Run".into(),
            preview: "execute · pending".into(),
            options: vec![
                PermissionOption { id: "deny".into(), kind: "reject_once".into(), name: "Deny".into() },
                PermissionOption { id: "always".into(), kind: "allow_always".into(), name: "Always".into() },
            ],
        };
        assert_eq!(bypass_option(&always_only), Some("always"));

        let reject_only = Permission {
            title: "Run".into(),
            preview: "execute · pending".into(),
            options: vec![
                PermissionOption { id: "deny".into(), kind: "reject_once".into(), name: "Deny".into() },
            ],
        };
        assert_eq!(bypass_option(&reject_only), None);
    }
}
