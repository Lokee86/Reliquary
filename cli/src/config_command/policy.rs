use super::*;
use reliquary_memory::{InferenceContract, MAX_PRESET_BYTES, OwnerId, RuntimePolicy};

fn read(path: &str) -> Result<Vec<u8>, ProductError> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_PRESET_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| invalid("cannot read policy input"))?;
    if bytes.len() > MAX_PRESET_BYTES {
        return Err(invalid("policy input too large"));
    }
    Ok(bytes)
}
fn number(args: &[String], name: &str) -> Result<u64, ProductError> {
    required_option(args, name)?
        .parse()
        .map_err(|_| invalid("invalid policy revision"))
}
fn options(args: &[String], pos: usize, extra: &[&str]) -> Result<(), ProductError> {
    let mut names = vec![("--config", false)];
    names.extend(extra.iter().map(|s| (*s, false)));
    validate_options(args, pos, &names)
}
fn contract(args: &[String], config: &ReliquaryConfig) -> Result<Value, ProductError> {
    match args.get(1).map(String::as_str) {
        Some("list") => {
            options(args, 2, &[])?;
            Ok(
                json!({"operations":RuntimePolicy::catalog()["operations"],"custom":config.policy().contracts.iter().map(|c|c.key()).collect::<Vec<_>>()}),
            )
        }
        Some("show") => {
            options(args, 3, &[])?;
            if let Some(c) = config
                .policy()
                .contracts
                .iter()
                .find(|c| c.key() == args[2])
            {
                return Ok(json!(c));
            }
            InferenceContract::describe_builtin(&args[2]).map_err(config_error)
        }
        Some("fork") => {
            options(args, 3, &["--id", "--revision"])?;
            let revision = u32::try_from(number(args, "--revision")?)
                .map_err(|_| invalid("invalid revision"))?;
            Ok(json!(
                InferenceContract::fork(&args[2], required_option(args, "--id")?, revision)
                    .map_err(config_error)?
            ))
        }
        Some(cmd @ ("validate" | "test")) => {
            options(
                args,
                2,
                if cmd == "test" {
                    &["--file", "--reply", "--schema"]
                } else {
                    &["--file"]
                },
            )?;
            let c: InferenceContract =
                serde_json::from_slice(&read(required_option(args, "--file")?)?)
                    .map_err(|_| invalid("invalid contract file"))?;
            c.validate().map_err(config_error)?;
            if cmd == "validate" {
                return Ok(json!({"valid":true,"contract":c.key()}));
            }
            let read_json = |p| {
                serde_json::from_slice::<Value>(&read(p)?)
                    .map_err(|_| invalid("invalid synthetic test input"))
            };
            let answer = option(args, "--reply").map(read_json).transpose()?;
            if c.operation == "dream.verify" {
                if option(args, "--schema").is_some() {
                    return Err(invalid("Dream verification uses its built-in schema"));
                }
                return c.verifier_preview(answer).map_err(config_error);
            }
            if let Some(path) = option(args, "--schema") {
                c.preview("", &read_json(path)?, answer)
                    .map_err(config_error)
            } else {
                let builtin =
                    InferenceContract::describe_builtin(&c.operation).map_err(config_error)?;
                let prompt = builtin["instructions"]
                    .as_str()
                    .ok_or_else(|| invalid("provide a synthetic schema for this operation"))?;
                c.preview(prompt, &builtin["schema"], answer)
                    .map_err(config_error)
            }
        }
        _ => Err(invalid("expected list, show, fork, validate or test")),
    }
}
pub(super) fn run(args: &[String]) -> Result<Value, ProductError> {
    let action = args[0].as_str();
    match action {
        "schema" => {
            options(args, 1, &[])?;
            return Ok(RuntimePolicy::schema());
        }
        "describe" => {
            options(args, 1, &[])?;
            return Ok(RuntimePolicy::catalog());
        }
        "show" => options(args, 1, &["--effective", "--owner"])?,
        "explain" => options(args, 2, &["--owner"])?,
        "preview" | "diff" => options(args, 1, &["--file", "--revision", "--owner"])?,
        "import" => {
            options(args, 1, &["--file", "--draft", "--owner"])?;
            if !args.iter().any(|v| v == "--draft") {
                return Err(invalid("import requires --draft"));
            }
        }
        "apply" => options(
            args,
            1,
            &["--file", "--expected-revision", "--digest", "--request-id"],
        )?,
        "rollback" => options(
            args,
            1,
            &[
                "--revision",
                "--expected-revision",
                "--digest",
                "--request-id",
            ],
        )?,
        "contract" => {}
        _ => options(args, 1, &[])?,
    }
    let owner = option(args, "--owner")
        .map(str::parse::<OwnerId>)
        .transpose()?;
    let path = config_path(args);
    let mut config = match ReliquaryConfig::inspect(path) {
        Err(ConfiguredRuntimeError::Io(io::ErrorKind::NotFound)) => {
            ReliquaryConfig::new_blank(path)
        }
        result => result.map_err(config_error)?,
    };
    let revision = config.policy_revision();
    match action {
        "history" => return Ok(json!({"revision":revision,"history":config.policy_history()})),
        "contract" => return contract(args, &config),
        "export" => {
            let mut policy = config.policy().clone();
            policy.owners.clear();
            return Ok(json!(policy));
        }
        "show" | "explain" => {
            let mut report = config
                .policy()
                .effective(owner, config.retrieval())
                .map_err(config_error)?;
            report["revision"] = json!(revision);
            report["stored"] =
                json!({"runtime":config.runtime_settings(),"fragments":config.fragments()});
            if action == "explain" {
                let name = &args[1];
                let value = report["systems"]
                    .get(name)
                    .or_else(|| report["operations"].get(name));
                if value.is_none()
                    && !RuntimePolicy::catalog()["operations"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|i| i[0] == *name)
                {
                    return Err(invalid("unknown operation or system"));
                }
                return Ok(
                    json!({"revision":revision,"owner":owner.map(|id|id.to_string()),"name":name,"settings":value,"uses_builtin":value.is_none_or(|v|if v.get("mode").is_some(){v["origin"]=="default"}else{v["contract"].is_null()}),"limits":report["limits"]}),
                );
            }
            return Ok(report);
        }
        _ => {}
    }
    let target = option(args, "--revision")
        .map(|_| number(args, "--revision"))
        .transpose()?;
    let draft = match (target, option(args, "--file")) {
        (Some(rev), None) => config.policy_at(rev).map_err(config_error)?,
        (None, Some(path)) => RuntimePolicy::parse(&read(path)?).map_err(config_error)?,
        _ => return Err(invalid("supply exactly one of --file or --revision")),
    };
    if matches!(action, "apply" | "rollback") {
        let expected = number(args, "--expected-revision")?;
        let digest = required_option(args, "--digest")?;
        let id = required_option(args, "--request-id")?;
        let result = match target {
            Some(rev) => config.rollback_policy(rev, expected, digest, id),
            None => config.apply_policy(draft, expected, digest, id),
        }
        .map_err(config_error)?;
        return Ok(json!(result));
    }
    config.preview_policy(&draft, owner).map_err(config_error)
}
