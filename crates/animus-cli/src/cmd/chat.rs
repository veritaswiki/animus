use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use animus_protocol::daemon_api::{ApprovalDecideRequest, RolloverRequest, RolloverResponse};
use animus_protocol::{
    AcpPermissionPolicy, AcpProviderKind, ChannelSpec, DaemonStreamEvent, GoalRunRequest,
    GoalRunResult, DEFAULT_GOAL_MAX_TURNS,
};
use anyhow::{bail, Context, Result};
use clap::Args;
use serde::Deserialize;
use tokio::io::AsyncReadExt;

use crate::cmd::daemon_client::DaemonControlClient;
use crate::cmd::safe_prefix;

const MAX_AT_FILES: usize = 8;
const MAX_AT_FILE_BYTES: usize = 128 * 1024;
const PROMPT_TURN_TIMEOUT: Duration = Duration::from_secs(600);
const GOAL_TURN_TIMEOUT: Duration = Duration::from_secs(1800);

fn non_empty(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    Text,
    Json,
}

#[derive(Debug, Clone, Args)]
pub struct ChatArgs {
    #[arg(short = 'p', long = "prompt")]
    pub prompt_flag: Option<String>,
    pub prompt_positional: Vec<String>,
    #[arg(short = 'c', long = "continue")]
    pub continue_session: bool,
    #[arg(long)]
    pub session: Option<String>,
    #[arg(long)]
    pub fork: Option<String>,
    #[arg(long)]
    pub cwd: Option<PathBuf>,
    #[arg(long)]
    pub provider: Option<String>,
    #[arg(long)]
    pub model: Option<String>,
    #[arg(long)]
    pub tier: Option<String>,
    #[arg(long)]
    pub thinking: Option<String>,
    #[arg(long)]
    pub host: Option<String>,
    #[arg(long)]
    pub policy: Option<String>,
    #[arg(long, default_value = "text")]
    pub mode: String,
}

impl ChatArgs {
    pub fn resolved_prompt(&self) -> Option<String> {
        non_empty(self.prompt_flag.as_deref())
            .map(ToOwned::to_owned)
            .or_else(|| {
                let joined = self.prompt_positional.join(" ");
                non_empty(Some(&joined)).map(ToOwned::to_owned)
            })
    }

    pub fn resolved_mode(&self, global_json: bool) -> Result<OutputMode> {
        if global_json {
            return Ok(OutputMode::Json);
        }
        match self.mode.trim().to_ascii_lowercase().as_str() {
            "text" | "" => Ok(OutputMode::Text),
            "json" => Ok(OutputMode::Json),
            other => bail!("invalid --mode '{other}'; expected 'text' or 'json'"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlashCommand {
    New,
    Resume(Option<String>),
    Model(String),
    Host(String),
    Goal {
        goal: String,
        verify: Option<String>,
    },
    Rollover,
    Approve(Option<String>),
    Quit,
}

pub fn parse_slash_command(line: &str) -> Option<Result<SlashCommand, String>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('/') {
        return None;
    }
    let mut parts = trimmed.splitn(2, char::is_whitespace);
    let cmd = parts.next().unwrap_or("");
    let rest = parts.next().map(str::trim).unwrap_or("");
    let opt = (!rest.is_empty()).then(|| rest.to_string());
    match cmd {
        "/new" => Some(Ok(SlashCommand::New)),
        "/quit" | "/exit" => Some(Ok(SlashCommand::Quit)),
        "/rollover" => Some(Ok(SlashCommand::Rollover)),
        "/resume" => Some(Ok(SlashCommand::Resume(opt))),
        "/approve" => Some(Ok(SlashCommand::Approve(opt))),
        "/model" => Some(opt.map(SlashCommand::Model).ok_or_else(|| "usage: /model <tier|model>".into())),
        "/host" => Some(opt.map(SlashCommand::Host).ok_or_else(|| "usage: /host <local|peer>".into())),
        "/goal" if !rest.is_empty() => match rest.split_once("--verify") {
            Some((g, v)) if !g.trim().is_empty() => Some(Ok(SlashCommand::Goal {
                goal: g.trim().to_string(),
                verify: non_empty(Some(v)).map(ToOwned::to_owned),
            })),
            Some(_) => Some(Err("usage: /goal <target> [--verify <cmd>]".into())),
            None => Some(Ok(SlashCommand::Goal { goal: rest.to_string(), verify: None })),
        },
        "/goal" => Some(Err("usage: /goal <target> [--verify <cmd>]".into())),
        other => Some(Err(format!(
            "unknown command '{other}'; available: /new, /resume, /model, /host, /goal, /rollover, /approve, /quit"
        ))),
    }
}

pub fn build_approval_decide_request(
    decision: &str,
    diff_sha256: &str,
    nonce: Option<&str>,
) -> ApprovalDecideRequest {
    ApprovalDecideRequest {
        decision: decision.to_string(),
        diff_sha256: diff_sha256.to_string(),
        nonce: nonce.map(ToOwned::to_owned),
        approver: Some("cli-operator".to_string()),
        reason: Some(format!("cli /approve decision={decision}")),
        attestation: None,
    }
}

pub fn format_stream_event_text(ev: &DaemonStreamEvent, active_session_id: &str) -> Option<String> {
    match ev {
        DaemonStreamEvent::TextDelta {
            session_id, delta, ..
        } if session_id == active_session_id => Some(delta.clone()),
        DaemonStreamEvent::ToolCallCompleted {
            session_id,
            tool_call_id,
            ok,
            summary,
            ..
        } if session_id == active_session_id => {
            let icon = if *ok { "·" } else { "✗" };
            let detail = summary
                .as_deref()
                .unwrap_or(if *ok { "ok" } else { "failed" });
            Some(format!(
                "\n{icon} {tool_call_id}: {}\n",
                safe_prefix(detail, 120)
            ))
        }
        DaemonStreamEvent::ToolActivityGroup {
            session_id,
            semantic_label,
            ..
        } if session_id == active_session_id => {
            Some(format!("\n· {}\n", safe_prefix(semantic_label, 120)))
        }
        DaemonStreamEvent::ApprovalRequested { proposal } => Some(format!(
            "\n\x1b[1;33m[APPROVAL {}]\x1b[0m {}\n{}\n  -> /approve {}\n",
            proposal.proposal_id,
            proposal.title,
            safe_prefix(&proposal.unified_diff, 400),
            proposal.proposal_id
        )),
        DaemonStreamEvent::Error {
            session_id,
            code,
            message,
        } if session_id
            .as_deref()
            .map_or(true, |sid| sid == active_session_id) =>
        {
            Some(format!("\n\x1b[1;31m[ERROR {code}]\x1b[0m {message}\n"))
        }
        DaemonStreamEvent::SessionRollover {
            old_session_id,
            new_session_id,
            ..
        } if old_session_id == active_session_id => Some(format!(
            "\n[rollover] {old_session_id} -> {new_session_id}\n"
        )),
        _ => None,
    }
}

pub async fn expand_at_file_references(cwd: &Path, prompt: &str) -> Result<String> {
    let mut paths: Vec<String> = Vec::new();
    for token in prompt.split_whitespace() {
        let Some(raw) = token.strip_prefix('@') else {
            continue;
        };
        let cleaned = raw.trim_end_matches([',', '.', ';', ':', ')', ']', '}']);
        if cleaned.is_empty() || paths.iter().any(|p| p == cleaned) {
            continue;
        }
        paths.push(cleaned.to_string());
        if paths.len() > MAX_AT_FILES {
            bail!("too many @file attachments (max {MAX_AT_FILES})");
        }
    }
    if paths.is_empty() {
        return Ok(prompt.to_string());
    }
    let canon_cwd = tokio::fs::canonicalize(cwd)
        .await
        .with_context(|| format!("failed to canonicalize cwd '{}'", cwd.display()))?;
    let mut attachments = String::new();
    for rel in paths {
        if rel.contains('\0') {
            bail!("@file path contains forbidden NUL byte");
        }
        let candidate = Path::new(&rel);
        let full = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            canon_cwd.join(candidate)
        };
        let meta = tokio::fs::symlink_metadata(&full)
            .await
            .with_context(|| format!("cannot inspect @file '{rel}'"))?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            bail!("@file '{rel}' must be a regular non-symlink file");
        }
        if meta.len() > MAX_AT_FILE_BYTES as u64 {
            bail!("@file '{rel}' exceeds {MAX_AT_FILE_BYTES} bytes");
        }
        let canon = tokio::fs::canonicalize(&full)
            .await
            .with_context(|| format!("failed to canonicalize @file '{rel}'"))?;
        if !canon.starts_with(&canon_cwd) {
            bail!("@file '{rel}' escapes workspace boundary");
        }
        let file = tokio::fs::File::open(&canon)
            .await
            .with_context(|| format!("failed to open @file '{rel}'"))?;
        let mut bytes = Vec::new();
        file.take(MAX_AT_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .await
            .with_context(|| format!("failed to read @file '{rel}'"))?;
        if bytes.len() > MAX_AT_FILE_BYTES {
            bail!("@file '{rel}' exceeds {MAX_AT_FILE_BYTES} bytes");
        }
        attachments.push_str(&format!(
            "\n\n<file path=\"{rel}\">\n{}\n</file>",
            String::from_utf8_lossy(&bytes)
        ));
    }
    Ok(format!("{prompt}{attachments}"))
}

#[derive(Debug, Deserialize)]
struct SessionInfo {
    session_id: String,
    #[serde(default)]
    cwd: String,
}

#[derive(Debug, Deserialize)]
struct ListSessionsResp {
    #[serde(default)]
    sessions: Vec<SessionInfo>,
}

#[derive(Debug, Deserialize)]
struct PromptResp {
    #[serde(default, alias = "responseText", alias = "response_text")]
    response_text: String,
}

#[derive(Debug, Deserialize)]
struct ApprovalChallengeView {
    approval_id: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    diff_sha256: String,
    #[serde(default)]
    diff_preview: Option<String>,
    #[serde(default)]
    nonce: String,
}

#[derive(Debug, Deserialize)]
struct ApprovalRecordView {
    challenge: ApprovalChallengeView,
    status: String,
}

#[derive(Debug, Deserialize)]
struct ListApprovalsResp {
    #[serde(default)]
    approvals: Vec<ApprovalRecordView>,
}

struct ChatState {
    client: DaemonControlClient,
    session_id: String,
    cwd: PathBuf,
    provider: Option<AcpProviderKind>,
    model: Option<String>,
    tier: Option<String>,
    thinking: Option<String>,
    host: String,
    policy: Option<AcpPermissionPolicy>,
    mode: OutputMode,
}

async fn create_session(
    client: &DaemonControlClient,
    cwd: &str,
    provider: Option<AcpProviderKind>,
    tier: Option<&str>,
    model: Option<&str>,
) -> Result<String> {
    let body =
        serde_json::json!({ "cwd": cwd, "provider": provider, "model_tier": tier, "model": model });
    let created: SessionInfo = client
        .post_json("/api/v1/sessions", &body)
        .await
        .context("failed to create daemon session")?;
    Ok(created.session_id)
}

pub async fn run(spec: &ChannelSpec, args: ChatArgs, global_json: bool) -> Result<()> {
    let mode = args.resolved_mode(global_json)?;
    let cwd = match args.cwd.clone() {
        Some(p) => p,
        None => std::env::current_dir().context("failed to determine current directory")?,
    };
    let provider = args
        .provider
        .as_deref()
        .map(AcpProviderKind::parse)
        .transpose()
        .map_err(|err| anyhow::anyhow!("invalid --provider: {err}"))?;
    let policy = args
        .policy
        .as_deref()
        .map(AcpPermissionPolicy::parse)
        .transpose()
        .map_err(|err| anyhow::anyhow!("invalid --policy: {err}"))?;
    let client = DaemonControlClient::from_spec(spec)?;
    let session_id = resolve_initial_session(&client, &cwd, &args, provider).await?;

    let mut st = ChatState {
        client,
        session_id,
        cwd,
        provider,
        model: args.model.clone(),
        tier: args.tier.clone(),
        thinking: args.thinking.clone(),
        host: non_empty(args.host.as_deref())
            .unwrap_or("local")
            .to_string(),
        policy,
        mode,
    };

    if let Some(prompt) = args.resolved_prompt() {
        return execute_prompt_turn(&mut st, &prompt).await;
    }
    run_repl(&mut st).await
}

async fn resolve_initial_session(
    client: &DaemonControlClient,
    cwd: &Path,
    args: &ChatArgs,
    provider: Option<AcpProviderKind>,
) -> Result<String> {
    if let Some(existing) = non_empty(args.session.as_deref()) {
        return Ok(existing.to_string());
    }
    let cwd_str = cwd.display().to_string();
    if let Some(fork_id) = non_empty(args.fork.as_deref()) {
        let source: SessionInfo = client
            .get_json(&format!("/api/v1/sessions/{fork_id}"))
            .await
            .with_context(|| format!("failed to fork session '{fork_id}'"))?;
        let fork_cwd = if source.cwd.is_empty() {
            cwd_str
        } else {
            source.cwd
        };
        return create_session(
            client,
            &fork_cwd,
            provider,
            args.tier.as_deref(),
            args.model.as_deref(),
        )
        .await;
    }
    if args.continue_session {
        if let Ok(list) = client
            .get_json::<ListSessionsResp>("/api/v1/sessions")
            .await
        {
            if let Some(found) = list
                .sessions
                .into_iter()
                .find(|s| s.cwd == cwd_str || s.cwd.is_empty())
            {
                return Ok(found.session_id);
            }
        }
    }
    create_session(
        client,
        &cwd_str,
        provider,
        args.tier.as_deref(),
        args.model.as_deref(),
    )
    .await
}

async fn read_stdin_line() -> Result<Option<String>> {
    let res = tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) => Ok(None),
            Ok(_) => Ok(Some(line)),
            Err(err) => Err(err),
        }
    })
    .await
    .context("stdin reader task failed")?;
    Ok(res?)
}

async fn run_repl(st: &mut ChatState) -> Result<()> {
    if st.mode == OutputMode::Text {
        println!(
            "animus [{}] (host={}, /quit to exit)",
            st.session_id, st.host
        );
    }
    loop {
        if st.mode == OutputMode::Text {
            print!("> ");
            let _ = std::io::stdout().flush();
        }
        let next = tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                if st.mode == OutputMode::Text {
                    println!("\n(use /quit to exit)");
                }
                continue;
            }
            res = read_stdin_line() => res?,
        };
        let Some(line) = next else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(parsed) = parse_slash_command(trimmed) {
            match parsed {
                Ok(SlashCommand::Quit) => break,
                Ok(cmd) => {
                    if let Err(err) = handle_slash_command(st, cmd).await {
                        eprintln!("\x1b[1;31merror:\x1b[0m {err}");
                    }
                }
                Err(msg) => eprintln!("{msg}"),
            }
            continue;
        }
        if let Err(err) = execute_prompt_turn(st, trimmed).await {
            eprintln!("\x1b[1;31merror:\x1b[0m {err}");
        }
    }
    Ok(())
}

async fn handle_slash_command(st: &mut ChatState, cmd: SlashCommand) -> Result<()> {
    match cmd {
        SlashCommand::New => {
            let cwd_str = st.cwd.display().to_string();
            st.session_id = create_session(
                &st.client,
                &cwd_str,
                st.provider,
                st.tier.as_deref(),
                st.model.as_deref(),
            )
            .await?;
            println!("session -> {}", st.session_id);
        }
        SlashCommand::Resume(Some(id)) => {
            let info: SessionInfo = st
                .client
                .get_json(&format!("/api/v1/sessions/{id}"))
                .await?;
            st.session_id = info.session_id;
            println!("resumed -> {}", st.session_id);
        }
        SlashCommand::Resume(None) => {
            let list: ListSessionsResp = st.client.get_json("/api/v1/sessions").await?;
            for sess in list.sessions.iter().take(10) {
                println!("  {}  {}", sess.session_id, sess.cwd);
            }
        }
        SlashCommand::Model(spec) => {
            if matches!(spec.as_str(), "fast" | "balanced" | "deep") {
                st.tier = Some(spec.clone());
                st.model = None;
                println!("tier -> {spec}");
            } else {
                st.model = Some(spec.clone());
                println!("model -> {spec}");
            }
        }
        SlashCommand::Host(host) => {
            st.host = host.clone();
            println!("host -> {host}");
        }
        SlashCommand::Goal { goal, verify } => {
            let req = GoalRunRequest {
                goal,
                cwd: Some(st.cwd.display().to_string()),
                verify_command: verify,
                max_turns: DEFAULT_GOAL_MAX_TURNS,
                permission_policy: st.policy,
                provider: st.provider,
                model_tier: st.tier.clone(),
                model: st.model.clone(),
                reasoning_effort: st.thinking.clone(),
            };
            let result: GoalRunResult = st
                .client
                .post_json_with_timeout(
                    &format!("/api/v1/sessions/{}/goal", st.session_id),
                    &req,
                    GOAL_TURN_TIMEOUT,
                )
                .await?;
            if st.mode == OutputMode::Json {
                println!("{}", serde_json::to_string(&result)?);
            } else {
                println!(
                    "goal {} [{}] turns={} verified={}: {}",
                    result.goal_id,
                    result.status,
                    result.turns_executed,
                    result.verification_passed,
                    result.final_summary
                );
            }
        }
        SlashCommand::Rollover => {
            let resp: RolloverResponse = st
                .client
                .post_json(
                    &format!("/api/v1/sessions/{}/rollover", st.session_id),
                    &RolloverRequest::default(),
                )
                .await?;
            st.session_id = resp.new_session_id.clone();
            println!(
                "rollover -> {} ({})",
                resp.new_session_id, resp.handoff_summary
            );
        }
        SlashCommand::Approve(target_id) => {
            let list: ListApprovalsResp = st.client.get_json("/api/v1/approvals").await?;
            let Some(rec) = list.approvals.into_iter().find(|a| {
                a.status == "pending"
                    && target_id
                        .as_deref()
                        .map_or(true, |id| a.challenge.approval_id == id)
            }) else {
                println!("no matching pending approval");
                return Ok(());
            };
            println!(
                "\x1b[1;33m[{}]\x1b[0m {}",
                rec.challenge.approval_id, rec.challenge.summary
            );
            if let Some(ref preview) = rec.challenge.diff_preview {
                println!("{}", safe_prefix(preview, 1024));
            }
            print!("Approve? [y/n]: ");
            let _ = std::io::stdout().flush();
            let Some(answer) = read_stdin_line().await? else {
                return Ok(());
            };
            let decision = match answer.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" => "approve",
                "n" | "no" => "reject",
                _ => {
                    println!("aborted");
                    return Ok(());
                }
            };
            let body = build_approval_decide_request(
                decision,
                &rec.challenge.diff_sha256,
                non_empty(Some(&rec.challenge.nonce)),
            );
            let path = format!("/api/v1/approvals/{}/decide", rec.challenge.approval_id);
            let _: serde_json::Value = st.client.post_json(&path, &body).await?;
            println!("approval {} -> {decision}", rec.challenge.approval_id);
        }
        SlashCommand::Quit => {}
    }
    Ok(())
}

async fn execute_prompt_turn(st: &mut ChatState, raw_prompt: &str) -> Result<()> {
    let prompt = expand_at_file_references(&st.cwd, raw_prompt).await?;
    let mut sse_rx = st.client.subscribe_events_sse("/api/v1/events").await.ok();
    let client = st.client.clone();
    let (session_id, host, provider, tier, model, thinking, cwd) = (
        st.session_id.clone(),
        st.host.clone(),
        st.provider,
        st.tier.clone(),
        st.model.clone(),
        st.thinking.clone(),
        st.cwd.display().to_string(),
    );

    let mut prompt_fut = Box::pin(async move {
        if host != "local" {
            let body = serde_json::json!({
                "targetHostId": host,
                "targetProvider": provider,
                "sessionId": session_id,
                "prompt": prompt,
                "cwd": cwd,
            });
            let resp: serde_json::Value = client
                .post_json_with_timeout("/api/v1/mesh/dispatch", &body, PROMPT_TURN_TIMEOUT)
                .await?;
            Ok::<String, anyhow::Error>(
                resp.get("output")
                    .or_else(|| resp.get("responseText"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            )
        } else {
            let body = serde_json::json!({
                "prompt": prompt,
                "provider": provider,
                "modelTier": tier,
                "model": model,
                "reasoningEffort": thinking,
            });
            let resp: PromptResp = client
                .post_json_with_timeout(
                    &format!("/api/v1/sessions/{session_id}/prompt"),
                    &body,
                    PROMPT_TURN_TIMEOUT,
                )
                .await?;
            Ok(resp.response_text)
        }
    });

    let mut saw_text_delta = false;
    loop {
        tokio::select! {
            biased;
            _ = tokio::signal::ctrl_c() => {
                let _ = st.client.post_json::<_, serde_json::Value>(
                    &format!("/api/v1/sessions/{}/cancel", st.session_id),
                    &serde_json::json!({}),
                ).await;
                if st.mode == OutputMode::Text {
                    println!("\n[cancelled]");
                }
                return Ok(());
            }
            res = &mut prompt_fut => {
                let final_text = res?;
                if st.mode == OutputMode::Json {
                    if !saw_text_delta && !final_text.is_empty() {
                        let ev = DaemonStreamEvent::TextDelta { session_id: st.session_id.clone(), turn: 0, delta: final_text };
                        println!("{}", serde_json::to_string(&ev)?);
                    }
                } else {
                    if !saw_text_delta && !final_text.is_empty() {
                        print!("{final_text}");
                    }
                    println!();
                }
                return Ok(());
            }
            maybe_ev = async {
                match sse_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(ev) = maybe_ev else {
                    sse_rx = None;
                    continue;
                };
                if matches!(&ev, DaemonStreamEvent::TextDelta { session_id, .. } if session_id == &st.session_id) {
                    saw_text_delta = true;
                }
                if st.mode == OutputMode::Json {
                    if let Ok(line) = serde_json::to_string(&ev) {
                        println!("{line}");
                    }
                } else if let Some(rendered) = format_stream_event_text(&ev, &st.session_id) {
                    print!("{rendered}");
                    let _ = std::io::stdout().flush();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use animus_protocol::{ApprovalLane, AttributionVerdict, EvolutionProposal, GeneComponent};
    use chrono::Utc;

    #[test]
    fn parses_all_seven_slash_commands_and_quit() {
        assert_eq!(parse_slash_command("hello"), None);
        assert_eq!(parse_slash_command("/new"), Some(Ok(SlashCommand::New)));
        assert_eq!(
            parse_slash_command("/resume"),
            Some(Ok(SlashCommand::Resume(None)))
        );
        assert_eq!(
            parse_slash_command("/resume sess-1"),
            Some(Ok(SlashCommand::Resume(Some("sess-1".to_string()))))
        );
        assert_eq!(
            parse_slash_command("/model deep"),
            Some(Ok(SlashCommand::Model("deep".to_string())))
        );
        assert_eq!(
            parse_slash_command("/host peer-01"),
            Some(Ok(SlashCommand::Host("peer-01".to_string())))
        );
        assert_eq!(
            parse_slash_command("/goal ship tests --verify cargo test"),
            Some(Ok(SlashCommand::Goal {
                goal: "ship tests".to_string(),
                verify: Some("cargo test".to_string())
            }))
        );
        assert_eq!(
            parse_slash_command("/rollover"),
            Some(Ok(SlashCommand::Rollover))
        );
        assert_eq!(
            parse_slash_command("/approve apr-9"),
            Some(Ok(SlashCommand::Approve(Some("apr-9".to_string()))))
        );
        assert_eq!(parse_slash_command("/quit"), Some(Ok(SlashCommand::Quit)));
    }

    #[test]
    fn formats_a1_single_line_tool_summary_and_approval() {
        let delta = DaemonStreamEvent::TextDelta {
            session_id: "s1".to_string(),
            turn: 1,
            delta: "tok".to_string(),
        };
        assert_eq!(
            format_stream_event_text(&delta, "s1").as_deref(),
            Some("tok")
        );
        assert_eq!(format_stream_event_text(&delta, "other"), None);

        let tool = DaemonStreamEvent::ToolCallCompleted {
            session_id: "s1".to_string(),
            turn: 1,
            tool_call_id: "read_file".to_string(),
            ok: true,
            summary: Some("read Cargo.toml (420 bytes)".to_string()),
        };
        let rendered = format_stream_event_text(&tool, "s1").unwrap();
        assert!(rendered.contains("· read_file: read Cargo.toml"));

        let apr = DaemonStreamEvent::ApprovalRequested {
            proposal: Box::new(EvolutionProposal {
                proposal_id: "apr-1".to_string(),
                component: GeneComponent::C5,
                title: "write_file".to_string(),
                rationale: "test".to_string(),
                target_path: "a.rs".to_string(),
                unified_diff: "+hello".to_string(),
                lane: ApprovalLane::Guarded,
                verdict: AttributionVerdict::NoEntry,
                experimental: false,
                quantified_goal: "test".to_string(),
                kill_date: Utc::now(),
                revert_rate: 0.0,
                parent_cas_hash: "abc".to_string(),
                candidate_cas_hash: None,
                created_at: Utc::now(),
            }),
        };
        let apr_rendered = format_stream_event_text(&apr, "s1").unwrap();
        assert!(apr_rendered.contains("[APPROVAL apr-1]"));
        assert!(apr_rendered.contains("/approve apr-1"));
    }

    #[test]
    fn builds_approval_decide_request_payload() {
        let req = build_approval_decide_request("approve", "deadbeef", Some("nonce-1"));
        assert_eq!(req.decision, "approve");
        assert_eq!(req.diff_sha256, "deadbeef");
        assert_eq!(req.nonce.as_deref(), Some("nonce-1"));
        assert_eq!(req.approver.as_deref(), Some("cli-operator"));
    }

    #[tokio::test]
    async fn expand_at_file_references_reads_valid_and_blocks_traversal_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("hello.txt");
        tokio::fs::write(&file, "world").await.unwrap();
        let expanded = expand_at_file_references(tmp.path(), "inspect @hello.txt")
            .await
            .unwrap();
        assert!(expanded.contains("<file path=\"hello.txt\">\nworld\n</file>"));

        let traversal = expand_at_file_references(tmp.path(), "read @../etc/passwd").await;
        assert!(traversal.is_err());

        #[cfg(unix)]
        {
            let link = tmp.path().join("link.txt");
            tokio::fs::symlink(&file, &link).await.unwrap();
            let symlink_err = expand_at_file_references(tmp.path(), "read @link.txt").await;
            assert!(symlink_err.is_err());
        }
    }
}
