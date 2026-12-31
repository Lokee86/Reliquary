use reliquary_memory::{
    CompatibilityProfileId, EntityId, MemoryHistoryLookup, MemoryHistoryStatus, MemoryId,
    Phylactery, ProductError, ProductErrorKind, Rel, RelationshipId, RewritePolicy,
    VerifiedCopyPlan, execute_profile_repair, execute_rewrite, plan_profile_repair,
    prune_archive_copy, prune_entity_descriptions_copy, prune_memory_copy,
    prune_relationship_descriptions_copy, reclaim_storage_copy, reconcile_rel,
};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, Write},
    path::Path,
    process::ExitCode,
};

const HELP: &str = r#"
Supported Reliquary 2.1 operator CLI

USAGE:
    reliquary setup [--config <FILE>]
    reliquary mcp --rel <PATH> [--phy <PATH>] [--config <FILE>] [--mount-rel <PATH>]... [--read-only]
    reliquary mcp --rel <PATH_OR_ID> --governance-config <FILE> --scope <ID> [--read-only]
    reliquary rel <COMMAND> [OPTIONS]
    reliquary phy <COMMAND> [OPTIONS]
    reliquary governance <CONFIG> <COMMAND> [OPTIONS]
    reliquary [--config <FILE>] config show [--effective [--owner ID]]
    reliquary [--config <FILE>] config describe|schema|history|export
    reliquary [--config <FILE>] config explain <SYSTEM|OPERATION> [--owner ID]
    reliquary [--config <FILE>] config preview|diff --file PRESET [--owner ID]
    reliquary [--config <FILE>] config apply --file PRESET --expected-revision N --digest HASH --request-id ID
    reliquary [--config <FILE>] config rollback --revision N --expected-revision N --digest HASH --request-id ID
    reliquary [--config <FILE>] config contract <list|show|fork|validate|test> [OPTIONS]
    reliquary [--config <FILE>] config verify [--online [--route <ROUTE>]]
    reliquary [--config <FILE>] config credential <list|add-api-key|login-codex|refresh-codex|remove>
    reliquary [--config <FILE>] config model <set-ROUTE|clear-ROUTE> [OPTIONS]

    --config defaults to reliquary.cfg. The operating system stores the credential master key.
    add-api-key <ID> prompts without echo. Use --stdin to read one line instead.
    set-ROUTE uses --model and --credential, plus --provider, --url,
    --reasoning, --dimensions, and --normalization as applicable.

REL COMMANDS:
    create <PATH> [--passphrase [--stdin]]
    encrypt <SOURCE> <DESTINATION> [--stdin]
    info <PATH> [--unlock [--stdin]]
    verify <PATH> [--stdin]
    repair-tail <PATH> [--stdin]
    import <PATH> --source <FILE> --format <chatgpt|normalized> [--start <TIME> --end <TIME>]
    process <PATH> --config <FILE> --until <idle|ready|entity-resolution> [--import <ID>] [--phy <PHY>] [--manual-system NAME] [--live-status]
    work <status|stop> <PATH> [--import <ID>]
    work close <PATH> --import <ID> --stage archive
    work resume <PATH> [--import <ID>] [--live-status] ...
    work lifecycle <PATH> --import <ID> [--phy <PATH>] [--profile-dir <DIR>] [--managed|--perception|--ego] [--resume-paused] [--lifecycle-status] [--background]
    vectors <status|build> <PATH> ...
    <insomnia|dream|entity-resolution|freshness> <status|run> <PATH> ...
    <perception|ego|managed> status <PATH> --phy <PHY>
    <perception|ego|managed> run <PATH> --phy <PHY> [--config <FILE>]
        [--profile-dir <PRIVATE_DIR>] [--wait-seconds <N>] [--retry-held-ego] [--import-drain] [--live-status]
    search <PATH> --query <TEXT> --mode <lexical|hybrid|semantic> [--scope <memory|archive>] [--config <FILE>] [--time-basis <source|mentioned> --from <RFC3339> --before <RFC3339>]
    query <PATH> --query <TEXT> --config <FILE> [--time-basis <source|mentioned> --from <RFC3339> --before <RFC3339>]
    interact <PATH> [--config <FILE>] [--commands <JSONL>]
    memory list <PATH> [--cursor <JSON>] [--limit <N>]
    memory <get|provenance|history> <PATH> <MEMORY_ID>
    memory add <PATH> --title <TEXT> --content <TEXT> --category <CATEGORY> --type <TYPE>
    archive conversations <PATH> [--cursor <JSON>] [--limit <N>]
    archive branches <PATH> <CONVERSATION_ID> [--limit <N>] [--cursor <JSON>]
    archive show <PATH> <CONVERSATION_ID> <LEAF_NODE_ID> [--cursor <JSON>] [--limit <N>]
    archive turn <PATH> <CONVERSATION_ID> <NODE_ID>
    archive build <PATH> [--config <FILE>] [--import <ID>]
    archive status <PATH>
    archive index <PATH>
    graph <neighbors|edge> <PATH> ...
    <entity|relationship|community> <list|get> <PATH> ...
    community recompute <PATH> [--apply]
    conversation <feed|status|finalize|cancel|checkpoint|stream|episode> <PATH> ...
    dependency list <PATH>
    dependency replace <PATH> --expected-generation <N> [--dependency <PATH>]... [--mount-rel <PATH>]...
    dependency resolve <PATH> [--mount-rel <PATH>]...
    context <inspect|plan|checkpoint> <PATH> <CONVERSATION_ID> <LEAF_NODE_ID> [--mount-rel <PATH>]...
        [--byte-budget <N>] [--summary-file <FILE>]
    source status <PATH> --import <ID>
    history memory <PATH> <MEMORY_ID> [--cut <VERSION>]
    history archive <PATH> [--offset <N>] [--limit <N>]
    history proof <PATH>
    rewrite <SOURCE> <DESTINATION> --policy <FILE> [--dry-run]
    prune memory <SOURCE> <DESTINATION> <MEMORY_ID>...
    prune archive <SOURCE> <DESTINATION> <CONVERSATION_ID>...
    prune entity <SOURCE> <DESTINATION> <ENTITY_ID>...
    prune relationship <SOURCE> <DESTINATION> <RELATIONSHIP_ID>...
    repair <SOURCE> <DESTINATION> --keep-profile <PROFILE_ID>...
    reclaim <SOURCE> <DESTINATION>
    reconcile <LEFT> <RIGHT> <DESTINATION>

PHY COMMANDS:
    create <PATH>
    info <PATH>
    verify <PATH>
    memory history <PATH> <MEMORY_ID> [--cut <VERSION>]

All successful command results are JSON. Copy operations never replace an
existing destination. There is deliberately no cva alias.
"#;

fn main() -> ExitCode {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if args.is_empty() || args == ["--help"] || args == ["-h"] {
        print!("reliquary {}{HELP}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.first().is_some_and(|argument| argument == "mcp") {
        return match mcp::run(&args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("{}", json!({"error":error_json(&error)}));
                ExitCode::FAILURE
            }
        };
    }
    match run_cli(args, io::stdin().lock(), io::stdout().lock()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{}", json!({"error":error_json(&error)}));
            ExitCode::FAILURE
        }
    }
}

fn strip_json_flag(args: Vec<String>) -> Result<Vec<String>, ProductError> {
    let mut cleaned = Vec::with_capacity(args.len());
    let mut seen_json = false;
    let mut iter = args.into_iter().peekable();
    while let Some(arg) = iter.next() {
        if arg == "--json" {
            if seen_json {
                return Err(invalid("duplicate CLI option: --json"));
            }
            seen_json = true;
            continue;
        }
        let takes_value = arg.starts_with("--")
            && !matches!(
                arg.as_str(),
                "--apply"
                    | "--dry-run"
                    | "--online"
                    | "--process"
                    | "--stdin"
                    | "--live-status"
                    | "--retry-held-ego"
                    | "--import-drain"
                    | "--read-only"
                    | "--passphrase"
                    | "--unlock"
                    | "--plain"
                    | "--version"
                    | "--help"
            );
        cleaned.push(arg);
        if takes_value && let Some(value) = iter.next() {
            cleaned.push(value);
        }
    }
    Ok(cleaned)
}

fn run_cli(
    args: Vec<String>,
    input: impl BufRead,
    mut output: impl Write,
) -> Result<bool, ProductError> {
    let mut args = strip_json_flag(args)?;
    if args.first().is_some_and(|arg| arg == "--config") {
        if args.len() < 3 || args[1].starts_with('-') || args[2].starts_with('-') {
            return Err(invalid("expected --config <FILE> followed by a command"));
        }
        args.rotate_left(2);
    }
    if args.starts_with(&["rel".to_owned(), "interact".to_owned()]) {
        return retrieval_command::interact(&args[2..], input, output);
    }
    let value = run(args, input)?;
    writeln!(output, "{value}")?;
    Ok(value["ok"] != false)
}

fn run(args: Vec<String>, input: impl BufRead) -> Result<Value, ProductError> {
    if args == ["--version"] || args == ["-V"] {
        return Ok(json!({"name":"reliquary","version":env!("CARGO_PKG_VERSION")}));
    }
    let family = args.first().map(String::as_str);
    if family == Some("setup") {
        return setup::run(&args[1..], input);
    }
    if family == Some("config") {
        return config_command::run(&args[1..], input);
    }
    if family == Some("governance") {
        return governance_command::run(&args[1..]);
    }
    if family == Some("phy") {
        return run_phy(&args[1..]);
    }
    if family != Some("rel") {
        return Err(reliquary_memory::ProductError::new(
            reliquary_memory::ProductErrorKind::Unsupported,
            "unsupported command family",
        ));
    }
    let command = args
        .get(1)
        .map(String::as_str)
        .ok_or_else(|| invalid("missing REL command"))?;
    match command {
        "create" => create(&args[2..], input),
        "encrypt" => encrypt(&args[2..], input),
        "info" => info(&args[2..], false, input),
        "verify" => info(&args[2..], true, input),
        "repair-tail" => repair_passphrase_tail(&args[2..], input),
        "history" => history(&args[2..]),
        "import" => import_command::run(&args[2..]),
        "process" => operational::process(&args[2..]),
        "work" => operational::work(&args[2..]),
        "vectors" | "insomnia" | "dream" | "entity-resolution" | "freshness" => {
            operational::stage(command, &args[2..])
        }
        "perception" | "ego" | "managed" => managed_stage::run(command, &args[2..]),
        "search" => retrieval_command::search(&args[2..]),
        "query" => retrieval_command::query(&args[2..]),
        "memory" => inspection::memory(&args[2..]),
        "archive" => inspection::archive(&args[2..]),
        "graph" => semantic_inspection::graph(&args[2..]),
        "entity" | "relationship" | "community" => {
            semantic_inspection::semantic(command, &args[2..])
        }
        "conversation" => conversation::run(&args[2..]),
        "context" => context_source::context(&args[2..]),
        "dependency" => rel_dependencies::run(&args[2..]),
        "source" => context_source::source(&args[2..]),
        "rewrite" => rewrite(&args[2..]),
        "prune" => prune(&args[2..]),
        "repair" => repair(&args[2..]),
        "reclaim" => reclaim(&args[2..]),
        "reconcile" => reconcile(&args[2..]),
        _ => Err(reliquary_memory::ProductError::new(
            reliquary_memory::ProductErrorKind::Unsupported,
            format!("unsupported REL command: {command}"),
        )),
    }
}

fn run_phy(args: &[String]) -> Result<Value, reliquary_memory::ProductError> {
    let command = args
        .first()
        .map(String::as_str)
        .ok_or_else(|| invalid("missing PHY command"))?;
    match command {
        "create" | "info" | "verify" => {
            validate_options(args, 2, &[])?;
            let path = &args[1];
            let info = match command {
                "create" => Phylactery::create(path)?.info()?,
                "info" => Phylactery::open(path)?.info()?,
                _ => Phylactery::verify(path)?,
            };
            Ok(json!({"operation":command,"verified":command=="verify","owner":info}))
        }
        "memory" if args.get(1).is_some_and(|value| value == "history") => {
            commands::memory_history(&args[1..], true)
        }
        "memory" => semantic_inspection::phy_memory(&args[1..]),
        "history" => commands::memory_history(&args[1..], true),
        _ => Err(reliquary_memory::ProductError::new(
            reliquary_memory::ProductErrorKind::Unsupported,
            format!("unsupported PHY command: {command}"),
        )),
    }
}

fn error_json(error: &ProductError) -> Value {
    match error.diagnostic() {
        Some(detail) => json!({
            "kind": error.kind(),
            "message": detail.summary(),
            "diagnostic": detail,
        }),
        None => json!({"kind": error.kind(), "message": error.message()}),
    }
}

#[path = "commands.rs"]
mod commands;
mod config_command;
mod context_source;
mod conversation;
mod governance_command;
mod import_command;
mod import_lifecycle_command;
mod inspection;
mod interaction_input;
mod interruption;
mod local_host;
mod managed_stage;
mod mcp;
mod operational;
#[cfg(test)]
mod operational_tests;
mod rel_dependencies;
mod rel_file;
mod retrieval_command;
mod semantic_inspection;
mod setup;
use commands::{
    create, encrypt, history, info, prune, reclaim, reconcile, repair, repair_passphrase_tail,
    rewrite,
};
#[path = "parse.rs"]
mod parse;
use parse::*;
