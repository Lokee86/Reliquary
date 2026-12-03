use super::{choice, existing_file, path_arg, prompt, required};
use crate::{import_command, invalid};
use reliquary_memory::ProductError;
use std::{io::BufRead, path::Path};

pub(super) fn guide(
    input: &mut dyn BufRead,
    executable: &Path,
    rel: &str,
    phy: Option<&str>,
    config: &str,
) -> Result<(), ProductError> {
    if choice(
        input,
        "Stage an existing conversation export now [yes/no]",
        &["yes", "no"],
    )? != 0
    {
        eprintln!(
            "Later, use rel import to stage a ChatGPT or normalized conversation export. Keep the import_id for rel process --until ready and rel work resume."
        );
        return Ok(());
    }

    let source = existing_file(&required(input, "Conversation export path")?)?;
    let format = ["chatgpt", "normalized"][choice(
        input,
        "Export format [chatgpt/normalized]",
        &["chatgpt", "normalized"],
    )?];
    let mut args = vec![rel, "--source", path_arg(&source)?, "--format", format];
    let window = if format == "chatgpt" {
        let start = prompt(
            input,
            "Start timestamp (RFC3339, inclusive, blank for the full export)",
        )?;
        if start.is_empty() {
            None
        } else {
            Some((
                start,
                required(input, "End timestamp (RFC3339, exclusive)")?,
            ))
        }
    } else {
        None
    };
    if let Some((start, end)) = &window {
        args.extend(["--start", start, "--end", end]);
    }
    if let Some(path) = phy {
        args.extend(["--phy", path]);
    }
    let report = import_command::run(&args.into_iter().map(str::to_owned).collect::<Vec<_>>())?;
    let import_id = report["import_id"]
        .as_str()
        .ok_or_else(|| invalid("import receipt is missing its ID"))?;
    eprintln!("Staged import {import_id}.");
    print_process_commands(path_arg(executable)?, rel, phy, config, import_id);
    Ok(())
}

fn print_process_commands(
    executable: &str,
    rel: &str,
    phy: Option<&str>,
    config: &str,
    import_id: &str,
) {
    let mut process = vec!["rel", "process", rel, "--until", "ready"];
    let mut resume = vec!["rel", "work", "resume", rel];
    for args in [&mut process, &mut resume] {
        args.extend(["--import", import_id, "--config", config]);
        if let Some(path) = phy {
            args.extend(["--phy", path]);
        }
    }
    let prefix = if cfg!(windows) { "& " } else { "" };
    eprintln!("Process the staged import:");
    eprintln!("{prefix}{}", shell_command(executable, &process));
    eprintln!("If processing is interrupted, resume from the same receipt:");
    eprintln!("{prefix}{}", shell_command(executable, &resume));
    eprintln!(
        "Run these commands before connecting a writable MCP client to the same owner files."
    );
}

fn shell_command(executable: &str, args: &[&str]) -> String {
    let escaped_quote = if cfg!(windows) { "''" } else { "'\\''" };
    std::iter::once(executable)
        .chain(args.iter().copied())
        .map(|argument| format!("'{}'", argument.replace('\'', escaped_quote)))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processing_commands_quote_paths_as_single_arguments() {
        let command = shell_command("/some place/reliquary", &["rel", "user's notes.rel"]);
        let expected = if cfg!(windows) {
            "'/some place/reliquary' 'rel' 'user''s notes.rel'"
        } else {
            "'/some place/reliquary' 'rel' 'user'\\''s notes.rel'"
        };
        assert_eq!(command, expected);
    }
}
