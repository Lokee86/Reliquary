//! Owner-local verified backup and recovery. The service transport does not expose these paths.

use super::*;
use crate::governance_keys::{CATALOG_NAME, RecoverySecret};
use reliquary_governance::{
    PolicyChange, PolicyMutation, PolicyRevision, PolicySnapshot, RequestId,
};
use reliquary_owner_session::RelWriter;
use serde::de::DeserializeOwned;
use std::fs::{File, OpenOptions};
use std::io::Read;
use subtle::ConstantTimeEq;

mod sealed_policy;
#[cfg(test)]
mod tests;

const POLICY: &str = "policy.sqlite3";
const SEALED_POLICY: &str = "policy.sealed";
const MANIFEST: &str = "backup.json";
const OWNER_DIR: &str = "owners";
const VERSION: u8 = 1;
const MAX_MANIFEST: u64 = 4096;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    profile: ProfileId,
    revision: PolicyRevision,
    keys: [u8; 32],
    policy: [u8; 32],
    owners: [u8; 32],
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SignedManifest {
    manifest: Manifest,
    authenticator: [u8; 32],
}

impl GovernedService {
    /// Create a verified encrypted backup at a new directory selected by the local operator.
    pub fn backup_profile(&self, destination: impl AsRef<Path>) -> Result<(), ProductError> {
        let _writes = self.writes.lock().map_err(|_| unavailable())?;
        let destination = new_destination(destination.as_ref())?;
        let stage = staging_directory(destination.parent().ok_or_else(verification)?)?;
        let stage = stage.path();
        let policy_stage = staging_directory(&self.directory)?;
        let policy_path = policy_stage.path().join(POLICY);
        let revision = self.catalog.backup_to(&policy_path).map_err(policy_error)?;
        let policy = open_policy(&policy_path, self.profile(), revision)?;
        self.keys
            .backup_to(&stage.join(CATALOG_NAME))
            .map_err(custody_error)?;
        let backup_keys = self.keys.same_store_at(stage).map_err(custody_error)?;
        let key = backup_keys.backup_auth_key().map_err(custody_error)?;
        sealed_policy::seal(
            &policy_path,
            &stage.join(SEALED_POLICY),
            self.profile(),
            &key,
        )?;
        let (owners, owner_digest) =
            copy_and_verify_owners(&self.directory, stage, &policy, &backup_keys)?;
        policy_stage.close().map_err(io_error)?;
        let manifest = Manifest {
            version: VERSION,
            profile: self.profile(),
            revision,
            keys: hash_file(&stage.join(CATALOG_NAME))?,
            policy: hash_file(&stage.join(SEALED_POLICY))?,
            owners: owner_digest,
        };
        let signed = SignedManifest {
            authenticator: authenticate(&manifest, &key)?,
            manifest,
        };
        let mut output = new_file(&stage.join(MANIFEST))?;
        serde_json::to_writer(&mut output, &signed).map_err(|_| verification())?;
        output.sync_all().map_err(io_error)?;
        drop(output);
        publish(
            stage,
            &destination,
            &owners,
            &[CATALOG_NAME, SEALED_POLICY],
            MANIFEST,
            || Ok(()),
        )
    }

    /// Restore into a new trusted directory after verifying the backup and recovery secret.
    /// The restored catalog remains closed to member admissions until reviewed.
    pub fn restore_profile(
        backup: impl AsRef<Path>,
        destination: impl AsRef<Path>,
        profile: ProfileId,
        recovery_secret: &str,
    ) -> Result<(), ProductError> {
        let secret = RecoverySecret::from_hex(recovery_secret).map_err(custody_error)?;
        restore(
            backup.as_ref(),
            destination.as_ref(),
            profile,
            &secret,
            |directory| ProfileKeys::open(directory, profile),
        )
    }

    /// Return the pending policy for review by the trusted local recovery operator.
    pub fn restored_profile_policy(&self) -> Result<PolicySnapshot, ProductError> {
        let actor = self
            .catalog
            .trusted_recovery_actor()
            .map_err(policy_error)?;
        let policy = self.catalog.snapshot(&actor).map_err(policy_error)?;
        if !policy.recovery_review_required {
            return Err(ProductError::invalid(
                "this profile has no pending restore review",
            ));
        }
        Ok(policy)
    }

    /// Reopen member admission for the exact policy revision reviewed by the local owner.
    pub fn review_restored_profile(&self, expected_revision: u64) -> Result<(), ProductError> {
        set_review(&self.catalog, PolicyRevision(expected_revision), false)
    }
}

fn restore(
    backup: &Path,
    destination: &Path,
    profile: ProfileId,
    secret: &RecoverySecret,
    open_keys: impl Fn(&Path) -> Result<ProfileKeys, KeyCustodyError>,
) -> Result<(), ProductError> {
    let destination = new_destination(destination)?;
    let stage = staging_directory(destination.parent().ok_or_else(verification)?)?;
    let stage = stage.path();
    let signed: SignedManifest = load_manifest(&backup.join(MANIFEST))?;
    let manifest = signed.manifest;
    if manifest.version != VERSION || manifest.profile != profile {
        return Err(verification());
    }

    let key_path = stage.join(CATALOG_NAME);
    copy_file(&backup.join(CATALOG_NAME), &key_path)?;
    let keys = open_keys(stage).map_err(custody_error)?;
    let recovered = keys.recovered_checkout(secret).map_err(custody_error)?;
    let key = recovered.backup_auth_key().map_err(custody_error)?;
    if !bool::from(authenticate(&manifest, &key)?.ct_eq(&signed.authenticator))
        || hash_file(&key_path)? != manifest.keys
    {
        return Err(verification());
    }

    let encrypted = stage.join(SEALED_POLICY);
    copy_file(&backup.join(SEALED_POLICY), &encrypted)?;
    if hash_file(&encrypted)? != manifest.policy {
        return Err(verification());
    }
    let policy_path = stage.join(POLICY);
    sealed_policy::open(&encrypted, &policy_path, profile, &key)?;
    let policy = open_policy(&policy_path, profile, manifest.revision)?;
    let (owners, owner_digest) = copy_and_verify_owners(backup, stage, &policy, &recovered)?;
    if owner_digest != manifest.owners {
        return Err(verification());
    }
    set_review(&policy, manifest.revision, true)?;
    OpenOptions::new()
        .write(true)
        .open(&policy_path)
        .and_then(|file| file.sync_all())
        .map_err(io_error)?;

    publish(
        stage,
        &destination,
        &owners,
        &[CATALOG_NAME],
        POLICY,
        || {
            open_keys(&destination)
                .map_err(custody_error)?
                .restore_wrapping_key(secret)
                .map_err(custody_error)
        },
    )
}

fn open_policy(
    path: &Path,
    profile: ProfileId,
    revision: PolicyRevision,
) -> Result<PolicyCatalog, ProductError> {
    let catalog = PolicyCatalog::open(path, profile).map_err(policy_error)?;
    if catalog.verify_backup(path).map_err(policy_error)? != revision {
        return Err(verification());
    }
    Ok(catalog)
}

fn set_review(
    catalog: &PolicyCatalog,
    revision: PolicyRevision,
    required: bool,
) -> Result<(), ProductError> {
    let actor = catalog.trusted_recovery_actor().map_err(policy_error)?;
    catalog
        .apply(
            &actor,
            &PolicyMutation {
                request_id: RequestId::new(),
                expected_revision: revision,
                changes: vec![PolicyChange::SetRecoveryReview(required)],
            },
        )
        .map_err(policy_error)?;
    Ok(())
}

fn copy_and_verify_owners(
    from: &Path,
    to: &Path,
    policy: &PolicyCatalog,
    keys: &ProfileKeys,
) -> Result<(Vec<OwnerId>, [u8; 32]), ProductError> {
    let actor = policy.trusted_recovery_actor().map_err(policy_error)?;
    let registration = policy.snapshot(&actor).map_err(policy_error)?.rels;
    let directory = to.join(OWNER_DIR);
    create_private_directory(&directory)?;
    let mut files = Vec::new();
    let mut owners = blake3::Hasher::new();
    for id in keys.backed_owner_ids().map_err(custody_error)? {
        if !registration.contains(&RelOwnerId::from_bytes(id)) {
            return Err(verification());
        }
        let record = keys
            .owner_file(id)
            .map_err(custody_error)?
            .filter(|record| record.installed)
            .ok_or_else(verification)?;
        let owner = OwnerId::from_bytes(id);
        let source = backup_owner_path(from, owner);
        let target = backup_owner_path(to, owner);
        copy_file(&source, &target)?;
        let key = keys.owner_key(record.header).map_err(custody_error)?;
        RelWriter::verify_protected_copy(&target, record.header, &key)?;
        owners.update(&id);
        owners.update(&hash_file(&target)?);
        files.push(owner);
    }
    Ok((files, *owners.finalize().as_bytes()))
}

fn backup_owner_path(directory: &Path, owner: OwnerId) -> PathBuf {
    directory.join(OWNER_DIR).join(format!("{owner}.rel"))
}

fn authenticate(manifest: &Manifest, key: &[u8; 32]) -> Result<[u8; 32], ProductError> {
    let bytes = serde_json::to_vec(manifest).map_err(|_| verification())?;
    Ok(*blake3::keyed_hash(key, &bytes).as_bytes())
}

fn load_manifest<T: DeserializeOwned>(path: &Path) -> Result<T, ProductError> {
    let mut body = Vec::new();
    open_regular(path)?
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut body)
        .map_err(io_error)?;
    if body.len() as u64 > MAX_MANIFEST {
        return Err(verification());
    }
    serde_json::from_slice(&body).map_err(|_| verification())
}

fn hash_file(path: &Path) -> Result<[u8; 32], ProductError> {
    let mut hash = blake3::Hasher::new();
    io::copy(&mut open_regular(path)?, &mut hash).map_err(io_error)?;
    Ok(*hash.finalize().as_bytes())
}

fn open_regular(path: &Path) -> Result<File, ProductError> {
    if !path.symlink_metadata().map_err(io_error)?.is_file() {
        return Err(verification());
    }
    File::open(path).map_err(io_error)
}

fn new_file(path: &Path) -> Result<File, ProductError> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(io_error)
}

fn copy_file(from: &Path, to: &Path) -> Result<(), ProductError> {
    let mut source = open_regular(from)?;
    let mut destination = new_file(to)?;
    io::copy(&mut source, &mut destination).map_err(io_error)?;
    destination.sync_all().map_err(io_error)
}

fn new_destination(path: &Path) -> Result<PathBuf, ProductError> {
    let name = path
        .file_name()
        .ok_or_else(|| ProductError::invalid("invalid backup or restore destination"))?;
    let parent = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let destination = parent.canonicalize().map_err(io_error)?.join(name);
    match destination.symlink_metadata() {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(destination),
        Err(error) => Err(io_error(error)),
        Ok(_) => Err(ProductError::new(
            ProductErrorKind::Conflict,
            "backup or restore requires a new destination",
        )),
    }
}

fn staging_directory(parent: &Path) -> Result<tempfile::TempDir, ProductError> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder
        .prefix(".reliquary-backup-")
        .tempdir_in(parent)
        .map_err(io_error)
}

fn create_private_directory(path: &Path) -> Result<(), ProductError> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(path).map_err(io_error)
}

fn sync_directory(path: &Path) -> Result<(), ProductError> {
    #[cfg(unix)]
    File::open(path)
        .and_then(|directory| directory.sync_all())
        .map_err(io_error)?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn publish(
    stage: &Path,
    destination: &Path,
    owners: &[OwnerId],
    files: &[&str],
    marker: &str,
    before_commit: impl FnOnce() -> Result<(), ProductError>,
) -> Result<(), ProductError> {
    create_private_directory(destination)?;
    let directory = destination.join(OWNER_DIR);
    create_private_directory(&directory)?;
    for file in files {
        fs::hard_link(stage.join(file), destination.join(file)).map_err(io_error)?;
    }
    for owner in owners {
        fs::hard_link(
            backup_owner_path(stage, *owner),
            backup_owner_path(destination, *owner),
        )
        .map_err(io_error)?;
    }
    sync_directory(&directory)?;
    sync_directory(destination)?;
    before_commit()?;
    // The manifest commits a backup. A reviewed-only policy catalog gates a restored profile.
    fs::hard_link(stage.join(marker), destination.join(marker)).map_err(io_error)?;
    sync_directory(destination)?;
    sync_directory(destination.parent().ok_or_else(verification)?)
}

fn verification() -> ProductError {
    ProductError::new(
        ProductErrorKind::Verification,
        "protected profile backup failed verification",
    )
}
