//! Create-only staging, then a durable pair decision at the existing mount names.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, OwnerSessionError>;
fn invalid() -> OwnerSessionError {
    OwnerSessionError::ManagementStale
}
fn storage(e: io::Error) -> OwnerSessionError {
    OwnerSessionError::Container(ContainerError::Io(e))
}

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Binding {
    path: PathBuf,
    owner: [u8; 16],
    old: [u8; 32],
    new: [u8; 32],
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    id: String,
    bindings: Vec<Binding>,
}

fn staging(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".upgrade-2.2");
    PathBuf::from(name)
}
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or_else(invalid)?).map_err(storage)?;
    file.write_all(bytes).map_err(storage)?;
    file.as_file().sync_all().map_err(storage)?;
    file.persist_noclobber(path).map_err(|e| storage(e.error))?;
    sync_dir(path.parent().ok_or_else(invalid)?)
}
fn sync_dir(_path: &Path) -> Result<()> {
    #[cfg(unix)]
    fs::File::open(_path)
        .and_then(|d| d.sync_all())
        .map_err(storage)?;
    Ok(())
}
fn physical(mut file: impl io::Read) -> Result<[u8; 32]> {
    let mut h = Sha256::new();
    io::copy(&mut file, &mut h).map_err(storage)?;
    Ok(h.finalize().into())
}
fn metadata(path: &Path) -> Result<Vec<u8>> {
    let info = path.symlink_metadata().map_err(storage)?;
    if !info.is_file() || info.len() > 128 * 1024 {
        return Err(invalid());
    }
    fs::read(path).map_err(storage)
}

fn install(path: &Path) -> Result<()> {
    let dir = staging(path);
    let old = dir.join("original.rel");
    let candidate = dir.join("verified.rel");
    if !old.try_exists().map_err(storage)? {
        fs::rename(path, &old).map_err(storage)?;
        sync_dir(&dir)?;
    }
    if !path.try_exists().map_err(storage)? {
        fs::hard_link(&candidate, path).map_err(storage)?;
        sync_dir(path.parent().ok_or_else(invalid)?)?;
    }
    Ok(())
}

impl RelWriter {
    fn stage_upgrade(&self, key: Option<&ProtectionKey>) -> Result<(Self, Binding)> {
        let path = self.move_path().canonicalize().map_err(storage)?;
        let dir = staging(&path);
        if dir.try_exists().map_err(storage)? {
            // An interrupted pre-decision copy is disposable. Preserve it in
            // place under a unique name, never overwrite an original or decision.
            if !dir.symlink_metadata().map_err(storage)?.is_dir()
                || ["commit", "original.rel", "installed"]
                    .iter()
                    .any(|file| dir.join(file).try_exists().unwrap_or(true))
            {
                return Err(invalid());
            }
            let intent = dir.join("intent");
            if intent.try_exists().map_err(storage)? {
                let old: Decision =
                    serde_json::from_slice(&metadata(&intent)?).map_err(|_| invalid())?;
                let first = old.bindings.first().ok_or_else(invalid)?;
                if staging(&first.path)
                    .join("commit")
                    .try_exists()
                    .map_err(storage)?
                {
                    return Err(invalid());
                }
            }
            let parent = dir.parent().ok_or_else(invalid)?;
            let aside = tempfile::Builder::new()
                .prefix(".interrupted-rel-upgrade-")
                .tempdir_in(parent)
                .map_err(storage)?;
            let interrupted = aside.keep().join("staging");
            fs::rename(&dir, interrupted).map_err(storage)?;
        }
        fs::create_dir(&dir).map_err(storage)?;
        sync_dir(dir.parent().ok_or_else(invalid)?)?;
        let staged = self.upgrade_for_move(&dir.join("verified.rel"), key)?;
        let row = Binding {
            path,
            owner: self.owner_id(),
            old: physical(self.container.physical_bytes()?)?,
            new: physical(staged.container.physical_bytes()?)?,
        };
        Ok((staged, row))
    }

    pub fn upgrade_move_pair(
        &mut self,
        to: &mut Self,
        id: &str,
        keys: [Option<&ProtectionKey>; 2],
    ) -> Result<()> {
        let mut decision = Decision {
            id: id.to_owned(),
            bindings: vec![],
        };
        let mut stages = Vec::new();
        for (writer, key) in [(&*self, keys[0]), (&*to, keys[1])] {
            if writer.needs_move_upgrade() {
                let (staged, row) = writer.stage_upgrade(key)?;
                decision.bindings.push(row);
                stages.push(staged);
            }
        }
        if stages.is_empty() {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&decision).map_err(|_| invalid())?;
        for row in &decision.bindings {
            write_new(&staging(&row.path).join("intent"), &bytes)?;
        }
        for ((staged, row), writer) in stages.iter().zip(&decision.bindings).zip(
            [&*self, &*to]
                .into_iter()
                .filter(|w| w.needs_move_upgrade()),
        ) {
            if !writer.container.names_same_file(&row.path)?
                || !staged
                    .container
                    .names_same_file(&staging(&row.path).join("verified.rel"))?
                || physical(writer.container.physical_bytes()?)? != row.old
            {
                return Err(invalid());
            }
        }
        write_new(&staging(&decision.bindings[0].path).join("commit"), &bytes)?;
        // A committed decision fences both old writers even if the first
        // install fails. Recovery can then only proceed toward 2.2.
        if self.needs_move_upgrade() {
            self.session.write_poisoned = true;
            self.checkpoint = None;
        }
        if to.needs_move_upgrade() {
            to.session.write_poisoned = true;
            to.checkpoint = None;
        }
        for ((mut staged, row), writer) in stages
            .into_iter()
            .zip(&decision.bindings)
            .zip([self, to].into_iter().filter(|w| w.needs_move_upgrade()))
        {
            install(&row.path)?;
            staged.container.rebind_installed_path(&row.path)?;
            staged.session.container_path = row.path.clone();
            *writer = staged;
            finish(&row.path)?;
        }
        Ok(())
    }

    /// Complete only a local installation whose original and replacement
    /// still match the exact committed witnesses. Never follow a remote write path.
    pub(super) fn recover_move_upgrade(
        path: &Path,
        expected: Option<[u8; 16]>,
        protection: Option<(ProtectedOwner, &ProtectionKey)>,
    ) -> Result<()> {
        let dir = staging(path);
        if !dir.try_exists().map_err(storage)?
            || dir.join("installed").try_exists().map_err(storage)?
        {
            return Ok(());
        }
        if !dir.symlink_metadata().map_err(storage)?.is_dir() {
            return Err(invalid());
        }
        let intent = dir.join("intent");
        if !intent.try_exists().map_err(storage)? {
            return Ok(());
        }
        let bytes = metadata(&intent)?;
        let decision: Decision = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
        let first = decision.bindings.first().ok_or_else(invalid)?;
        if !first.path.is_absolute()
            || decision.bindings.len() > 2
            || decision.id.is_empty()
            || decision.id.len() > 128
        {
            return Err(invalid());
        }
        let commit = staging(&first.path).join("commit");
        if !commit.try_exists().map_err(storage)? {
            return Ok(());
        }
        if metadata(&commit)? != bytes {
            return Err(invalid());
        }
        let local = dir.canonicalize().map_err(storage)?;
        let row = decision
            .bindings
            .iter()
            .find(|r| staging(&r.path) == local)
            .ok_or_else(invalid)?;
        let original = dir.join("original.rel");
        if expected.is_some_and(|id| id != row.owner) {
            return Err(invalid());
        }
        let old = if original.try_exists().map_err(storage)? {
            original.as_path()
        } else {
            path
        };
        let new = dir.join("verified.rel");
        let open = |file: &Path| -> Result<Container> {
            if !file.symlink_metadata().map_err(storage)?.is_file() {
                return Err(invalid());
            }
            Ok(match protection {
                Some((owner, key)) => {
                    Container::prepare_protected_checkpoint_open(file, true, owner, key)?
                        .finish(None)?
                        .0
                }
                None => Container::open_writer_for(file, FileKind::Reliquary, Some(row.owner))?,
            })
        };
        let before = open(old)?;
        let after = open(&new)?;
        if physical(before.physical_bytes()?)? != row.old
            || physical(after.physical_bytes()?)? != row.new
            || (old != path
                && path.try_exists().map_err(storage)?
                && !after.names_same_file(path)?)
        {
            return Err(invalid());
        }
        before.verify_rel_upgrade(&after)?;
        install(path)?;
        if !after.names_same_file(path)? || physical(after.physical_bytes()?)? != row.new {
            return Err(invalid());
        }
        finish(path)
    }
}
fn finish(path: &Path) -> Result<()> {
    let dir = staging(path);
    write_new(&dir.join("installed"), b"2.2")?;
    fs::remove_file(dir.join("verified.rel")).map_err(storage)
}

#[test]
fn recover_move_upgrade_between_installations() {
    let temp = tempfile::tempdir().unwrap();
    let mut bindings = Vec::new();
    for owner in [1u8, 2] {
        let path = temp.path().join(format!("{owner}.rel"));
        drop(RelWriter::create_current_path(&path, [owner; 16]).unwrap());
        let mut bytes = fs::read(&path).unwrap();
        bytes[10] = 1;
        fs::write(&path, bytes).unwrap();
        let writer = RelWriter::open_path_for_owner(&path, Some([owner; 16])).unwrap();
        let (candidate, row) = writer.stage_upgrade(None).unwrap();
        assert_eq!(candidate.owner_id(), row.owner);
        bindings.push(row);
    }
    let decision = Decision {
        id: "recovery".into(),
        bindings,
    };
    let bytes = serde_json::to_vec(&decision).unwrap();
    let [a, b] = decision.bindings.as_slice() else {
        unreachable!()
    };
    for row in [a, b] {
        write_new(&staging(&row.path).join("intent"), &bytes).unwrap();
        assert!(
            RelWriter::open_path_for_owner(&row.path, Some(row.owner))
                .unwrap()
                .needs_move_upgrade()
        );
    }
    write_new(&staging(&a.path).join("commit"), &bytes).unwrap();
    install(&a.path).unwrap();
    assert!(RelWriter::open_path_for_owner(&b.path, Some(a.owner)).is_err());
    assert_eq!(fs::read(&b.path).unwrap()[10], 1);
    for row in [b, a] {
        let mounted = RelWriter::open_path_for_owner(&row.path, Some(row.owner)).unwrap();
        assert!(!mounted.needs_move_upgrade());
        assert_eq!(mounted.owner_id(), row.owner);
        assert_eq!(
            fs::read(staging(&row.path).join("original.rel")).unwrap()[10],
            1
        );
        assert!(staging(&row.path).join("installed").is_file());
    }
}
