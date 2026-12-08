//! Interactive standalone setup using the existing CLI admission and import paths.

use crate::local_host::{LocalHost, RelAccess};
use crate::{invalid, option, validate_options};
use reliquary_memory::{Phylactery, ProductError, Rel};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
};

mod models;
mod source_import;

pub(crate) fn run(args: &[String], mut input: impl BufRead) -> Result<Value, ProductError> {
    validate_options(args, 0, &[("--config", false)])?;
    let executable = env::current_exe()?;
    let command = path_arg(&executable)?;
    let rel = OwnerFile::choose(&mut input, "REL")?;
    let read_only = choice(
        &mut input,
        "MCP access [read-only/write]",
        &["read-only", "write"],
    )? == 0;
    let mut launch = vec![
        "mcp".to_owned(),
        "--rel".to_owned(),
        path_arg(&rel.path)?.to_owned(),
    ];
    let protected = if rel.create {
        false
    } else if let Some(header) = Rel::protected_info(&rel.path)? {
        if header.is_passphrase_protected() {
            return Err(invalid(
                "passphrase-protected RELs cannot be configured for headless plain MCP; unlock or enroll the REL in a governing service first",
            ));
        }
        true
    } else {
        false
    };
    if protected {
        if option(args, "--config").is_some() {
            return Err(invalid(
                "configure model routes in the governing service's runtime_config",
            ));
        }
        let config = existing_file(&required(&mut input, "Governance configuration path")?)?;
        let scope = required(&mut input, "Governance scope ID")?;
        crate::governance_command::target(&config, path_arg(&rel.path)?, &scope)?;
        launch.extend([
            "--governance-config".to_owned(),
            path_arg(&config)?.to_owned(),
            "--scope".to_owned(),
            scope,
        ]);
        eprintln!(
            "Start the governing service before connecting. MCP opens browser sign-in and uses the service's registered PHY and current grants."
        );
    } else {
        plain_setup(
            &mut input,
            &executable,
            &rel,
            read_only,
            option(args, "--config"),
            &mut launch,
        )?;
    }
    if read_only {
        launch.push("--read-only".to_owned());
    }
    eprintln!("Copy the JSON from stdout into your MCP client configuration.");
    Ok(json!({"mcpServers":{"reliquary":{"command":command,"args":launch}}}))
}

fn plain_setup(
    input: &mut dyn BufRead,
    executable: &Path,
    rel: &OwnerFile,
    read_only: bool,
    config_path: Option<&str>,
    launch: &mut Vec<String>,
) -> Result<(), ProductError> {
    let phy = match choice(
        input,
        "Private PHY [none/existing/new]",
        &["none", "existing", "new"],
    )? {
        0 => None,
        selected => Some(OwnerFile::prompt_path(input, "PHY", selected == 2)?),
    };
    let mut parents = Vec::new();
    loop {
        let parent = prompt(input, "Parent REL to mount read-only (blank to finish)")?;
        if parent.is_empty() {
            break;
        }
        let parent = existing_file(&parent)?;
        if parent == rel.path || parents.contains(&parent) {
            return Err(invalid(
                "parent REL paths must be distinct from the primary REL and each other",
            ));
        }
        parents.push(parent);
    }
    let purpose = models::Purpose::choose(input)?;
    let mut config = models::prepare(input, purpose, config_path)?;
    let mut paths = vec![rel.path.as_path()];
    paths.extend(phy.iter().map(|owner| owner.path.as_path()));
    paths.extend(parents.iter().map(PathBuf::as_path));
    if let Some(config) = &config {
        paths.push(config.path());
    }
    for (index, path) in paths.iter().enumerate() {
        if paths[..index].contains(path) {
            return Err(invalid("setup paths must be distinct"));
        }
        path_arg(path)?;
    }

    let access = if read_only {
        RelAccess::View
    } else {
        RelAccess::Operate
    };
    let primary = path_arg(&rel.path)?;
    let private = phy
        .as_ref()
        .map(|owner| path_arg(&owner.path))
        .transpose()?;
    let mounts = parents
        .iter()
        .map(|path| path_arg(path))
        .collect::<Result<Vec<_>, _>>()?;

    // Check selected existing owners before creating either destination.
    if rel.create {
        if let Some(path) = private.filter(|_| phy.as_ref().is_some_and(|owner| !owner.create)) {
            Phylactery::open(path)?;
        }
        for mount in &mounts {
            crate::rel_file::read(mount, |owner| owner.info())?;
        }
        Rel::create(&rel.path)?;
        eprintln!("Created REL at {}", rel.path.display());
    } else if phy.as_ref().is_some_and(|owner| owner.create) {
        LocalHost::open_with_rel_mounts(primary, None, access, &mounts)?;
    }
    if let Some(owner) = phy.as_ref().filter(|owner| owner.create) {
        Phylactery::create(&owner.path)?;
        eprintln!("Created PHY at {}", owner.path.display());
    }
    // Admission uses the same lease mode and explicit parent mounts as launch.
    LocalHost::open_with_rel_mounts(primary, private, access, &mounts)?;

    if let Some(config) = &mut config {
        config.publish()?;
    }
    if let Some(path) = private {
        launch.extend(["--phy".to_owned(), path.to_owned()]);
    }
    if let Some(config) = &config {
        launch.extend(["--config".to_owned(), path_arg(config.path())?.to_owned()]);
    }
    for mount in mounts {
        launch.extend(["--mount-rel".to_owned(), mount.to_owned()]);
    }
    if purpose == models::Purpose::Import {
        let config = config
            .as_ref()
            .expect("import requires selected model routes");
        source_import::guide(
            input,
            executable,
            primary,
            private,
            path_arg(config.path())?,
        )?;
    }
    Ok(())
}

struct OwnerFile {
    path: PathBuf,
    create: bool,
}

impl OwnerFile {
    fn choose(input: &mut dyn BufRead, kind: &str) -> Result<Self, ProductError> {
        let create = choice(
            input,
            &format!("{kind} [existing/new]"),
            &["existing", "new"],
        )? == 1;
        Self::prompt_path(input, kind, create)
    }

    fn prompt_path(
        input: &mut dyn BufRead,
        kind: &str,
        create: bool,
    ) -> Result<Self, ProductError> {
        let path = if create {
            new_file(&required(input, &format!("New {kind} path"))?)?
        } else {
            existing_file(&required(input, &format!("Existing {kind} path"))?)?
        };
        Ok(Self { path, create })
    }
}

fn path_arg(path: &Path) -> Result<&str, ProductError> {
    path.to_str()
        .ok_or_else(|| invalid("setup paths must be UTF-8"))
}

fn existing_file(value: &str) -> Result<PathBuf, ProductError> {
    let path = fs::canonicalize(value)?;
    if !fs::metadata(&path)?.is_file() {
        return Err(invalid("expected an existing file"));
    }
    Ok(path)
}

fn new_file(value: &str) -> Result<PathBuf, ProductError> {
    let path = env::current_dir()?.join(value);
    let name = path
        .file_name()
        .ok_or_else(|| invalid("expected a new file path"))?;
    let parent = path
        .parent()
        .ok_or_else(|| invalid("expected a parent directory"))?;
    let path = fs::canonicalize(parent)?.join(name);
    match fs::symlink_metadata(&path) {
        Ok(_) => Err(invalid("new file path already exists")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path),
        Err(error) => Err(error.into()),
    }
}

fn choice(input: &mut dyn BufRead, label: &str, values: &[&str]) -> Result<usize, ProductError> {
    loop {
        let answer = prompt(input, label)?;
        if let Some(index) = values
            .iter()
            .position(|value| value.eq_ignore_ascii_case(answer.trim()))
        {
            return Ok(index);
        }
        eprintln!("Choose {}.", values.join(" or "));
    }
}

fn required(input: &mut dyn BufRead, label: &str) -> Result<String, ProductError> {
    loop {
        let value = prompt(input, label)?;
        if !value.trim().is_empty() {
            return Ok(value);
        }
        eprintln!("A value is required.");
    }
}

fn prompt(input: &mut dyn BufRead, label: &str) -> Result<String, ProductError> {
    const LIMIT: u64 = 16 * 1024;
    {
        let mut output = io::stderr().lock();
        write!(output, "{label}: ")?;
        output.flush()?;
    }
    let mut value = String::new();
    let size = input.take(LIMIT + 1).read_line(&mut value)?;
    if size == 0 {
        return Err(invalid(
            "setup input ended before all choices were supplied",
        ));
    }
    if size as u64 > LIMIT {
        return Err(invalid("setup input line exceeds 16 KiB"));
    }
    Ok(value.trim_end_matches(['\r', '\n']).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_setup_creates_only_the_explicit_owner_and_reopens_it() {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".test-tmp")
            .join(format!("setup-exact-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let selected = fs::canonicalize(&directory)
            .unwrap()
            .join("Project workspace.rel");
        let path = path_arg(&selected).unwrap();
        let wizard_input = format!("new\n{path}\nread-only\nnone\n\nexact\n");
        let result = run(&[], wizard_input.as_bytes()).unwrap();
        let launch = &result["mcpServers"]["reliquary"];
        assert_eq!(launch["command"], json!(env::current_exe().unwrap()));
        assert_eq!(launch["args"], json!(["mcp", "--rel", path, "--read-only"]));
        let identity = Rel::open(&selected).unwrap().owner_id();

        assert!(run(&[], wizard_input.as_bytes()).is_err());
        let existing_input = format!("existing\n{path}\nread-only\nnone\n\nexact\n");
        assert_eq!(run(&[], existing_input.as_bytes()).unwrap(), result);
        assert_eq!(Rel::open(&selected).unwrap().owner_id(), identity);
        fs::remove_file(&selected).unwrap();
        fs::remove_dir(&directory).unwrap();
    }

    #[test]
    fn incomplete_setup_fails_before_creating_any_owner() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(format!("uncommitted-setup-{}.rel", std::process::id()));
        let input = format!("new\n{}\n", path.display());
        assert!(run(&[], input.as_bytes()).is_err());
        assert!(!path.exists());
    }
}
