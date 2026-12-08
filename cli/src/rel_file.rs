//! Owner-local passphrase interaction for normal REL commands.

use reliquary_memory::{Gateway, OwnerId, OwnerKind, ProductError, ProductErrorKind, Rel, RelRead};
use std::{
    io::{self, BufRead, IsTerminal, Write},
    path::Path,
};
use zeroize::Zeroizing;

pub(crate) fn has_passphrase(path: &Path) -> bool {
    Rel::protected_info(path)
        .is_ok_and(|info| info.is_some_and(|header| header.is_passphrase_protected()))
}

pub(crate) fn prompt_secret(prompt: &str) -> io::Result<Zeroizing<String>> {
    if !io::stdin().is_terminal() {
        return Err(io::Error::new(
            io::ErrorKind::NotConnected,
            "interactive secret prompt requires a terminal",
        ));
    }
    // Keep interactive prompts off stdout so JSON output and MCP stdio framing stay intact.
    let mut stderr = io::stderr().lock();
    stderr.write_all(prompt.as_bytes())?;
    stderr.flush()?;
    drop(stderr);
    rpassword::read_password().map(Zeroizing::new)
}

pub(crate) fn prompt() -> Result<Zeroizing<String>, ProductError> {
    Ok(prompt_secret("REL passphrase: ")?)
}

pub(crate) fn passphrase(
    input: &mut impl BufRead,
    stdin: bool,
    confirm: bool,
) -> Result<Zeroizing<String>, ProductError> {
    if stdin {
        let mut secret = Zeroizing::new(String::new());
        input.read_line(&mut secret)?;
        if secret.ends_with('\n') {
            secret.pop();
            if secret.ends_with('\r') {
                secret.pop();
            }
        }
        return Ok(secret);
    }
    let secret = prompt()?;
    if confirm {
        let repeated = prompt_secret("Confirm REL passphrase: ")?;
        if *secret != *repeated {
            return Err(super::invalid("REL passphrase confirmation did not match"));
        }
    }
    Ok(secret)
}

pub(crate) fn mount(
    gateway: &Gateway,
    path: impl AsRef<Path>,
    writable: bool,
) -> Result<OwnerId, ProductError> {
    let path = path.as_ref();
    match gateway.mount_owner_path(path, OwnerKind::Rel, writable, None) {
        Err(error) if error.kind() == ProductErrorKind::Unauthorized && has_passphrase(path) => {
            gateway.mount_rel_with_passphrase(path, &prompt()?, writable, None)
        }
        result => result,
    }
}

pub(crate) fn read<T>(
    path: impl AsRef<Path>,
    read: impl FnOnce(&RelRead<'_>) -> Result<T, ProductError>,
) -> Result<T, ProductError> {
    let path = path.as_ref();
    if has_passphrase(path) {
        Rel::read_with_passphrase(path, &prompt()?, read)
    } else {
        Rel::read(path, read)
    }
}
