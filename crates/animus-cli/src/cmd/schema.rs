use std::cmp::Reverse;

use anyhow::{bail, Result};
use clap::{Arg, ArgAction, Args, Command};
use serde::Serialize;
use serde_json::{json, Value};

const SCHEMA_VERSION: &str = "1";

#[derive(Debug, Args)]
pub struct SchemaArgs {
    #[arg(help = "Optional subcommand path (e.g. memory frame)")]
    pub command: Vec<String>,
}

#[derive(Debug, Args)]
pub struct SearchArgs {
    #[arg(
        help = "Case-insensitive query matched against commands, aliases, descriptions, and flags"
    )]
    pub query: String,
    #[arg(
        long,
        default_value_t = 20,
        help = "Maximum number of matched commands to return"
    )]
    pub limit: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SchemaResponse {
    pub schema_version: &'static str,
    pub binary: String,
    pub version: Option<String>,
    pub command: CommandSchema,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CommandSchema {
    pub name: String,
    pub command_path: Vec<String>,
    pub full_command: String,
    pub about: Option<String>,
    pub aliases: Vec<String>,
    pub arguments: Vec<ArgSchema>,
    pub subcommands: Vec<CommandSchema>,
    pub output_schema: Option<Value>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ArgSchema {
    pub id: String,
    pub long: Option<String>,
    pub short: Option<String>,
    pub value_names: Vec<String>,
    pub required: bool,
    pub positional: bool,
    pub global: bool,
    pub takes_value: bool,
    pub multiple: bool,
    pub default_values: Vec<String>,
    pub possible_values: Vec<String>,
    pub help: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SearchResponse {
    pub schema_version: &'static str,
    pub query: String,
    pub total_matches: usize,
    pub matches: Vec<SearchMatch>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SearchMatch {
    pub name: String,
    pub command_path: Vec<String>,
    pub full_command: String,
    pub about: Option<String>,
    pub aliases: Vec<String>,
    pub score: u32,
    pub matched_fields: Vec<String>,
}

pub fn run_schema(root: Command, args: SchemaArgs, _json: bool) -> Result<()> {
    let response = build_command_schema(&root, &args.command)?;
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}

pub fn run_search(root: Command, args: SearchArgs, _json: bool) -> Result<()> {
    let response = search_command_schemas(&root, &args.query, args.limit);
    println!("{}", serde_json::to_string_pretty(&response)?);
    Ok(())
}

pub fn build_command_schema(root: &Command, path_query: &[String]) -> Result<SchemaResponse> {
    let binary = root.get_name().to_string();
    let version = root.get_version().map(str::to_string);
    let mut current = root;
    let mut resolved_path = Vec::with_capacity(path_query.len());

    for raw_segment in path_query {
        let segment = raw_segment.trim();
        if let Some(next) = find_subcommand(current, segment) {
            resolved_path.push(next.get_name().to_string());
            current = next;
        } else {
            let mut available: Vec<String> = visible_subcommands(current)
                .into_iter()
                .map(|sub| sub.get_name().to_string())
                .collect();
            available.sort();
            let prefix = format_full_command(&binary, &resolved_path);
            if available.is_empty() {
                bail!("unknown subcommand '{segment}' under '{prefix}'; no subcommands available");
            }
            bail!(
                "unknown subcommand '{segment}' under '{prefix}'; available subcommands: {}",
                available.join(", ")
            );
        }
    }

    Ok(SchemaResponse {
        schema_version: SCHEMA_VERSION,
        binary: binary.clone(),
        version,
        command: command_to_schema(current, &binary, &resolved_path),
    })
}

pub fn search_command_schemas(root: &Command, query: &str, limit: usize) -> SearchResponse {
    let trimmed = query.trim();
    let normalized = trimmed.to_ascii_lowercase();
    let tokens: Vec<&str> = normalized.split_whitespace().collect();
    if tokens.is_empty() {
        return SearchResponse {
            schema_version: SCHEMA_VERSION,
            query: trimmed.to_string(),
            total_matches: 0,
            matches: Vec::new(),
        };
    }

    let binary = root.get_name().to_string();
    let root_schema = command_to_schema(root, &binary, &[]);
    let mut matches = Vec::new();
    collect_search_matches(&root_schema, &normalized, &tokens, &mut matches);
    matches.sort_by(|a, b| {
        Reverse(a.score)
            .cmp(&Reverse(b.score))
            .then_with(|| a.full_command.cmp(&b.full_command))
    });

    let total_matches = matches.len();
    if limit == 0 {
        matches.clear();
    } else {
        matches.truncate(limit);
    }

    SearchResponse {
        schema_version: SCHEMA_VERSION,
        query: trimmed.to_string(),
        total_matches,
        matches,
    }
}

fn find_subcommand<'a>(cmd: &'a Command, segment: &str) -> Option<&'a Command> {
    if segment.is_empty() {
        return None;
    }
    visible_subcommands(cmd).into_iter().find(|sub| {
        sub.get_name().eq_ignore_ascii_case(segment)
            || sub
                .get_all_aliases()
                .any(|a| a.eq_ignore_ascii_case(segment))
    })
}

fn visible_subcommands(cmd: &Command) -> Vec<&Command> {
    cmd.get_subcommands()
        .filter(|sub| sub.get_name() != "help" && !sub.is_hide_set())
        .collect()
}

fn command_to_schema(cmd: &Command, binary: &str, command_path: &[String]) -> CommandSchema {
    let mut aliases: Vec<String> = cmd.get_all_aliases().map(str::to_string).collect();
    aliases.sort();
    aliases.dedup();

    let arguments = cmd
        .get_arguments()
        .filter(|a| !a.is_hide_set())
        .map(arg_to_schema)
        .collect();
    let mut subcommands: Vec<CommandSchema> = visible_subcommands(cmd)
        .into_iter()
        .map(|sub| {
            let mut sub_path = command_path.to_vec();
            sub_path.push(sub.get_name().to_string());
            command_to_schema(sub, binary, &sub_path)
        })
        .collect();
    subcommands.sort_by(|a, b| a.name.cmp(&b.name));

    CommandSchema {
        name: cmd.get_name().to_string(),
        command_path: command_path.to_vec(),
        full_command: format_full_command(binary, command_path),
        about: cmd.get_about().map(ToString::to_string),
        aliases,
        arguments,
        subcommands,
        output_schema: output_schema_for(command_path),
    }
}

fn arg_to_schema(arg: &Arg) -> ArgSchema {
    let value_names = arg
        .get_value_names()
        .map(|names| names.iter().map(|n| n.as_str().to_string()).collect())
        .unwrap_or_default();
    let multiple = matches!(arg.get_action(), ArgAction::Append | ArgAction::Count)
        || arg.get_num_args().is_some_and(|r| r.max_values() > 1);
    let default_values = arg
        .get_default_values()
        .iter()
        .map(|v| v.to_string_lossy().into_owned())
        .collect();
    let possible_values = arg
        .get_possible_values()
        .into_iter()
        .filter(|v| !v.is_hide_set())
        .map(|v| v.get_name().to_string())
        .collect();

    ArgSchema {
        id: arg.get_id().as_str().to_string(),
        long: arg.get_long().map(str::to_string),
        short: arg.get_short().map(|ch| ch.to_string()),
        value_names,
        required: arg.is_required_set(),
        positional: arg.is_positional(),
        global: arg.is_global_set(),
        takes_value: arg.get_action().takes_values(),
        multiple,
        default_values,
        possible_values,
        help: arg.get_help().map(ToString::to_string),
    }
}

fn format_full_command(binary: &str, command_path: &[String]) -> String {
    if command_path.is_empty() {
        binary.to_string()
    } else {
        format!("{binary} {}", command_path.join(" "))
    }
}

fn output_schema_for(command_path: &[String]) -> Option<Value> {
    let top = command_path.first().map(String::as_str)?;
    let schema = match top {
        "schema" => json!({
            "type": "object",
            "required": ["schema_version", "binary", "command"],
            "properties": { "schema_version": { "type": "string" }, "binary": { "type": "string" }, "version": { "type": ["string", "null"] }, "command": { "type": "object" } }
        }),
        "search" => json!({
            "type": "object",
            "required": ["schema_version", "query", "total_matches", "matches"],
            "properties": { "schema_version": { "type": "string" }, "query": { "type": "string" }, "total_matches": { "type": "integer" }, "matches": { "type": "array" } }
        }),
        "task" => {
            json!({ "type": "object", "properties": { "task_id": { "type": "string" }, "status": { "type": "string" }, "summary": { "type": "object" }, "tasks": { "type": "array" } } })
        }
        "gate" => {
            json!({ "type": "object", "required": ["schema_version", "channel", "passed", "summary", "checks"], "properties": { "schema_version": { "type": "string" }, "channel": { "type": "string" }, "passed": { "type": "boolean" }, "summary": { "type": "object" }, "checks": { "type": "array" } } })
        }
        "channel" => {
            json!({ "type": "object", "required": ["channel", "profile_dir", "http_port"], "properties": { "channel": { "type": "string" }, "profile_dir": { "type": "string" }, "http_port": { "type": "integer" }, "macos_bundle_id": { "type": "string" }, "systemd_service": { "type": "string" } } })
        }
        "doctor" => {
            json!({ "type": "object", "required": ["channel", "passed", "warned", "failed", "checks"], "properties": { "channel": { "type": "string" }, "passed": { "type": "integer" }, "warned": { "type": "integer" }, "failed": { "type": "integer" }, "checks": { "type": "array" } } })
        }
        "memory" => {
            json!({ "type": "object", "properties": { "frame_id": { "type": "string" }, "used_bytes": { "type": "integer" }, "max_bytes": { "type": "integer" }, "slots": { "type": "array" } } })
        }
        _ => return None,
    };
    Some(schema)
}

fn collect_search_matches(
    node: &CommandSchema,
    query: &str,
    tokens: &[&str],
    out: &mut Vec<SearchMatch>,
) {
    if let Some((score, matched_fields)) = score_command(node, query, tokens) {
        out.push(SearchMatch {
            name: node.name.clone(),
            command_path: node.command_path.clone(),
            full_command: node.full_command.clone(),
            about: node.about.clone(),
            aliases: node.aliases.clone(),
            score,
            matched_fields,
        });
    }
    for sub in &node.subcommands {
        collect_search_matches(sub, query, tokens, out);
    }
}

fn score_command(node: &CommandSchema, query: &str, tokens: &[&str]) -> Option<(u32, Vec<String>)> {
    let name_l = node.name.to_ascii_lowercase();
    let full_l = node.full_command.to_ascii_lowercase();
    let about_l = node
        .about
        .as_deref()
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let aliases_l: Vec<String> = node
        .aliases
        .iter()
        .map(|a| a.to_ascii_lowercase())
        .collect();

    let mut total_score: u32 = 0;
    let mut matched_fields = Vec::new();

    for token in tokens {
        let mut token_score: u32 = 0;
        if name_l == *token {
            token_score += 100;
            push_unique(&mut matched_fields, "name");
        } else if name_l.contains(token) {
            token_score += 60;
            push_unique(&mut matched_fields, "name");
        }
        if aliases_l.iter().any(|a| a == token) {
            token_score += 90;
            push_unique(&mut matched_fields, "aliases");
        } else if aliases_l.iter().any(|a| a.contains(token)) {
            token_score += 50;
            push_unique(&mut matched_fields, "aliases");
        }
        if full_l.contains(token) {
            token_score += 40;
            push_unique(&mut matched_fields, "full_command");
        }
        if !about_l.is_empty() && about_l.contains(token) {
            token_score += 25;
            push_unique(&mut matched_fields, "about");
        }
        if node.arguments.iter().any(|arg| {
            arg.id.to_ascii_lowercase().contains(token)
                || arg
                    .long
                    .as_deref()
                    .is_some_and(|l| l.to_ascii_lowercase().contains(token))
        }) {
            token_score += 20;
            push_unique(&mut matched_fields, "arguments");
        }
        if node.arguments.iter().any(|arg| {
            arg.help
                .as_deref()
                .is_some_and(|h| h.to_ascii_lowercase().contains(token))
        }) {
            token_score += 10;
            push_unique(&mut matched_fields, "argument_help");
        }
        if token_score == 0 {
            return None;
        }
        total_score += token_score;
    }

    if full_l.contains(query) {
        total_score += 30;
    }
    if !about_l.is_empty() && about_l.contains(query) {
        total_score += 15;
    }
    matched_fields.sort();
    Some((total_score, matched_fields))
}

fn push_unique(target: &mut Vec<String>, value: &str) {
    if !target.iter().any(|item| item == value) {
        target.push(value.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::{Arg, Command};

    fn sample_cli() -> Command {
        Command::new("animus")
            .version("0.9.0")
            .about("Animus autonomous engineering CLI")
            .arg(
                Arg::new("json")
                    .long("json")
                    .global(true)
                    .action(ArgAction::SetTrue)
                    .help("Emit JSON"),
            )
            .subcommand(
                Command::new("memory")
                    .about("Inspect and update memory frames")
                    .visible_alias("mem")
                    .alias("m")
                    .subcommand(
                        Command::new("frame")
                            .about("Inspect a specific memory frame")
                            .visible_alias("fr")
                            .arg(
                                Arg::new("namespace")
                                    .long("namespace")
                                    .short('n')
                                    .default_value("default")
                                    .help("Memory namespace filter"),
                            ),
                    )
                    .subcommand(Command::new("hidden_debug").hide(true)),
            )
            .subcommand(
                Command::new("doctor")
                    .about("Run environment diagnostics")
                    .visible_alias("diag")
                    .arg(
                        Arg::new("fix")
                            .long("fix")
                            .action(ArgAction::SetTrue)
                            .help("Attempt remediation"),
                    ),
            )
            .subcommand(Command::new("help").about("Synthetic help command"))
    }

    #[test]
    fn root_schema_is_deterministic_and_sorted() {
        let cli = sample_cli();
        let first = build_command_schema(&cli, &[]).expect("root schema");
        let second = build_command_schema(&cli, &[]).expect("root schema repeat");
        assert_eq!(first, second);
        assert_eq!(
            serde_json::to_string_pretty(&first).expect("json 1"),
            serde_json::to_string_pretty(&second).expect("json 2")
        );
        let sub_names: Vec<&str> = first
            .command
            .subcommands
            .iter()
            .map(|s| s.name.as_str())
            .collect();
        assert_eq!(sub_names, vec!["doctor", "memory"]);
        let memory = &first.command.subcommands[1];
        assert_eq!(memory.aliases, vec!["m", "mem"]);
        assert!(memory.output_schema.is_some());
        assert_eq!(memory.subcommands.len(), 1);
        assert_eq!(memory.subcommands[0].name, "frame");
    }

    #[test]
    fn path_resolution_supports_canonical_and_alias() {
        let cli = sample_cli();
        let canonical =
            build_command_schema(&cli, &["memory".into(), "frame".into()]).expect("canonical");
        let aliased = build_command_schema(&cli, &["MEM".into(), "fr".into()]).expect("aliased");
        assert_eq!(canonical, aliased);
        assert_eq!(canonical.command.full_command, "animus memory frame");
        assert_eq!(canonical.command.command_path, vec!["memory", "frame"]);
        assert_eq!(
            canonical.command.arguments[0].default_values,
            vec!["default"]
        );
    }

    #[test]
    fn unknown_subcommand_returns_error_with_candidates() {
        let cli = sample_cli();
        let err = build_command_schema(&cli, &["memory".into(), "missing".into()])
            .expect_err("expected error");
        let msg = err.to_string();
        assert!(msg.contains("missing") && msg.contains("frame"));
    }

    #[test]
    fn search_ranks_matches_supports_multi_token_aliases_and_limit() {
        let cli = sample_cli();
        let alias_hits = search_command_schemas(&cli, "diag", 10);
        assert_eq!(alias_hits.total_matches, 1);
        assert_eq!(alias_hits.matches[0].full_command, "animus doctor");

        let multi_token = search_command_schemas(&cli, "memory namespace", 10);
        assert_eq!(multi_token.total_matches, 1);
        assert_eq!(multi_token.matches[0].full_command, "animus memory frame");

        let ranked = search_command_schemas(&cli, "memory", 1);
        assert_eq!(ranked.total_matches, 2);
        assert_eq!(ranked.matches.len(), 1);
        assert_eq!(ranked.matches[0].full_command, "animus memory");

        let zero_limit = search_command_schemas(&cli, "memory", 0);
        assert_eq!(zero_limit.total_matches, 2);
        assert!(zero_limit.matches.is_empty());
    }
}
