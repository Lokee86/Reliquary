//! Local-only registration and recovery of protected owner files.

use super::*;
use crate::governance_keys::{OwnerFile, RecoverySecret};
use reliquary_owner_session::{ProtectedCopyWitness, ProtectionKey, RelWriter};
use std::fs::{File, OpenOptions};

impl GovernedService {
    /// Provision the service-account credential and an encrypted recovery
    /// bundle. Only the trusted local service launcher calls this method.
    pub fn provision_keys(&self, secret: &str) -> Result<(), ProductError> {
        let secret = RecoverySecret::from_hex(secret).map_err(custody_error)?;
        self.keys.provision(&secret).map_err(custody_error)?;
        Ok(())
    }

    /// A local recovery operation uses the owner-held secret for this profile.
    pub fn recover_keys(&self, secret: &str) -> Result<(), ProductError> {
        let secret = RecoverySecret::from_hex(secret).map_err(custody_error)?;
        self.keys
            .restore_wrapping_key(&secret)
            .map_err(custody_error)
    }

    /// Rewrap the existing owner keys under a new service credential.
    /// A pending secure-store retirement can be retried by the operator.
    pub fn rotate_keys(&self, secret: &str) -> Result<bool, ProductError> {
        let _writes = self.writes.lock().map_err(|_| unavailable())?;
        let secret = RecoverySecret::from_hex(secret).map_err(custody_error)?;
        let old = self.keys.recovery_bundle().map_err(custody_error)?;
        let outcome = self
            .keys
            .rotate_wrapping_key(old.wrapping_id(), &secret)
            .map_err(custody_error)?;
        Ok(outcome.retirement_pending)
    }

    /// Generate a recovery secret for immediate delivery on a local terminal
    /// or to an owner-controlled credential store.
    pub fn generate_recovery_secret<T>(deliver: impl FnOnce(&str) -> T) -> Result<T, ProductError> {
        let secret = RecoverySecret::generate().map_err(custody_error)?;
        Ok(secret.with_hex(deliver))
    }

    /// Enroll a quiesced REL staged by its operator under this service's
    /// private custody directory. The source stays in custody after cutover.
    pub fn convert_rel_in_custody(
        &self,
        source: impl AsRef<Path>,
    ) -> Result<OwnerId, ProductError> {
        let _writes = self.writes.lock().map_err(|_| unavailable())?;
        let custody = self
            .directory
            .join("custody")
            .canonicalize()
            .map_err(io_error)?;
        let source = source.as_ref().canonicalize().map_err(io_error)?;
        if !source.starts_with(&custody) || !source.is_file() {
            return Err(ProductError::invalid(
                "stage the quiesced REL in this service's private custody directory",
            ));
        }
        let writer = RelWriter::open_path_current(source)?;
        let owner = OwnerId::from_bytes(writer.owner_id());
        self.require_registered_rel(owner)?;
        let witness = writer.protected_source_witness()?;
        let (registration, key) = self.prepare_install(owner, Some(&witness))?;
        if registration.installed {
            self.open_registered(&registration, &key)?;
            return Ok(owner);
        }
        let stage = self.stage_path(owner);
        if !self.owner_path(owner).exists() {
            if stage.exists()
                && !RelWriter::verify_protected_copy(&stage, registration.header, &key)
                    .is_ok_and(|found| found == witness)
            {
                fs::remove_file(&stage).map_err(io_error)?;
            }
            if !stage.exists() {
                writer.write_protected_copy(&stage, registration.header, &key)?;
            }
        }
        self.finish_install(registration, &key)?;
        Ok(owner)
    }

    /// Create the protected file before any data can be admitted to the owner.
    /// The owner ID must already be bound in the shared governing catalog.
    pub fn create_protected_rel(&self, owner: OwnerId) -> Result<(), ProductError> {
        let _writes = self.writes.lock().map_err(|_| unavailable())?;
        self.require_registered_rel(owner)?;
        let (registration, key) = self.prepare_install(owner, None)?;
        if registration.installed {
            return Err(ProductError::new(
                ProductErrorKind::Conflict,
                "a protected REL is already registered for this owner",
            ));
        }
        let stage = self.stage_path(owner);
        if !self.owner_path(owner).exists() {
            if stage.exists()
                && RelWriter::verify_protected_copy(&stage, registration.header, &key).is_err()
            {
                fs::remove_file(&stage).map_err(io_error)?;
            }
            if !stage.exists() {
                drop(RelWriter::create_protected_path(
                    &stage,
                    registration.header,
                    &key,
                )?);
            }
        }
        self.finish_install(registration, &key)
    }

    fn require_registered_rel(&self, owner: OwnerId) -> Result<(), ProductError> {
        let operator = self
            .catalog
            .trusted_recovery_actor()
            .map_err(policy_error)?;
        let policy = self.catalog.snapshot(&operator).map_err(policy_error)?;
        if policy
            .rels
            .contains(&RelOwnerId::from_bytes(owner.as_bytes()))
        {
            Ok(())
        } else {
            Err(ProductError::invalid(
                "bind this REL to the governing profile before enrolling its file",
            ))
        }
    }

    pub(super) fn prepare_install(
        &self,
        owner: OwnerId,
        witness: Option<&ProtectedCopyWitness>,
    ) -> Result<(OwnerFile, ProtectionKey), ProductError> {
        if let Some(record) = self
            .keys
            .owner_file(owner.as_bytes())
            .map_err(custody_error)?
        {
            if record.witness.as_ref() != witness && !(record.installed && witness.is_none()) {
                return Err(ProductError::new(
                    ProductErrorKind::Conflict,
                    "an owner enrollment already uses a different source",
                ));
            }
            let key = self.keys.owner_key(record.header).map_err(custody_error)?;
            return Ok((record, key));
        }
        if self.owner_path(owner).exists() || self.stage_path(owner).exists() {
            return Err(ProductError::new(
                ProductErrorKind::Conflict,
                "protected owner destination is occupied",
            ));
        }
        let (header, key) = self
            .keys
            .allocate_owner_key(owner.as_bytes())
            .map_err(custody_error)?;
        self.keys
            .stage_owner(header, witness)
            .map_err(custody_error)?;
        Ok((
            OwnerFile {
                header,
                witness: witness.cloned(),
                installed: false,
            },
            key,
        ))
    }

    pub(super) fn mount_registered(&self, owner: OwnerId) -> Result<(), ProductError> {
        let _writes = self.writes.lock().map_err(|_| unavailable())?;
        let mut registration = self
            .keys
            .owner_file(owner.as_bytes())
            .map_err(custody_error)?
            .ok_or_else(locked)?;
        let key = self
            .keys
            .owner_key(registration.header)
            .map_err(custody_error)?;
        if !registration.installed {
            if !self.owner_path(owner).exists() && !self.stage_path(owner).exists() {
                return Err(locked());
            }
            self.finish_install(registration, &key)?;
            registration = self
                .keys
                .owner_file(owner.as_bytes())
                .map_err(custody_error)?
                .ok_or_else(locked)?;
        }
        self.open_registered(&registration, &key)
    }

    pub(super) fn verify_registered<T>(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        let requests = [target.request(Permission::VerifyOwner)];
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        let _writes = self.writes.lock().map_err(|_| unavailable())?;
        let owner = target.owner;
        let registration = self
            .keys
            .owner_file(owner.as_bytes())
            .map_err(custody_error)?
            .filter(|registration| registration.installed)
            .ok_or_else(locked)?;
        let key = self
            .keys
            .owner_key(registration.header)
            .map_err(custody_error)?;
        let mounted = self
            .gateway
            .record(owner)
            .is_ok_and(|(_, kind, mounted)| kind == OwnerKind::Rel && mounted);
        if mounted {
            self.gateway.quiesce(owner)?;
        }
        let proof =
            RelWriter::verify_protected_copy(self.owner_path(owner), registration.header, &key)?;
        if mounted {
            self.open_registered(&registration, &key)?;
        }
        let value = encode(proof)?;
        self.publish(session, &requests, || publish(value))
    }

    pub(super) fn copy_registered<T>(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        let requests = [target.request(Permission::CopyOwner)];
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        self.ensure_mounted(target.owner)?;
        let stage = self.stage_artifact()?;
        let candidate = stage.path().join("owner.rel");
        let (header, key) = {
            let _writes = self.writes.lock().map_err(|_| unavailable())?;
            let record = self
                .keys
                .owner_file(target.owner.as_bytes())
                .map_err(custody_error)?
                .filter(|record| record.installed)
                .ok_or_else(locked)?;
            let key = self.keys.owner_key(record.header).map_err(custody_error)?;
            super::backup::copy_file(&self.owner_path(target.owner), &candidate)?;
            (record.header, key)
        };
        let proof = RelWriter::verify_protected_copy(&candidate, header, &key)?;
        self.publish_artifact(session, &requests, &candidate, |id| {
            publish(
                serde_json::json!({"artifact_id": id, "owner_id": target.owner, "proof": proof}),
            )
        })
    }

    pub(super) fn stage_artifact(&self) -> Result<tempfile::TempDir, ProductError> {
        let directory = self.directory.join("artifacts");
        fs::create_dir_all(&directory).map_err(io_error)?;
        tempfile::Builder::new()
            .prefix(".staged-")
            .tempdir_in(directory)
            .map_err(io_error)
    }

    pub(super) fn publish_artifact<T>(
        &self,
        session: &GovernedPhySession,
        requests: &[AccessRequest],
        candidate: &Path,
        publish: impl FnOnce(Uuid) -> T,
    ) -> Result<T, ProductError> {
        let artifact_id = Uuid::new_v4();
        let directory = self.directory.join("artifacts");
        let destination = directory.join(format!("{artifact_id}.rel"));
        self.publish(session, requests, || {
            fs::hard_link(candidate, destination).map_err(io_error)?;
            sync_owner_directory(&directory)?;
            Ok(publish(artifact_id))
        })?
    }

    pub(super) fn repair_registered<T>(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        let requests = [target.request(Permission::RepairOwner)];
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        let _writes = self.writes.lock().map_err(|_| unavailable())?;
        let owner = target.owner;
        let registration = self
            .keys
            .owner_file(owner.as_bytes())
            .map_err(custody_error)?
            .filter(|registration| registration.installed)
            .ok_or_else(locked)?;
        let key = self
            .keys
            .owner_key(registration.header)
            .map_err(custody_error)?;
        let mounted = self
            .gateway
            .record(owner)
            .is_ok_and(|(_, kind, mounted)| kind == OwnerKind::Rel && mounted);
        if mounted {
            self.gateway.quiesce(owner)?;
        }
        let plan = RelWriter::prepare_protected_tail_repair(
            self.owner_path(owner),
            registration.header,
            &key,
        )?;
        let changed = plan.is_some();
        if let Some(plan) = plan {
            self.publish(session, &requests, || plan.apply())??;
        }
        if mounted {
            self.open_registered(&registration, &key)?;
        }
        self.publish(session, &requests, || publish(Value::Bool(changed)))
    }

    fn open_registered(
        &self,
        registration: &OwnerFile,
        key: &ProtectionKey,
    ) -> Result<(), ProductError> {
        let path = self.owner_path(OwnerId::from_bytes(registration.header.owner_id));
        if !registration.installed
            || ProtectedOwner::inspect(&path).map_err(|_| locked())? != Some(registration.header)
        {
            return Err(locked());
        }
        self.gateway
            .mount_protected_rel(&path, registration.header, key)?;
        Ok(())
    }

    fn finish_install(
        &self,
        registration: OwnerFile,
        key: &ProtectionKey,
    ) -> Result<(), ProductError> {
        let owner = OwnerId::from_bytes(registration.header.owner_id);
        let destination = self.owner_path(owner);
        let stage = self.stage_path(owner);
        let from_stage = !destination.exists();
        let candidate = if from_stage { &stage } else { &destination };
        let verified = RelWriter::verify_protected_copy(candidate, registration.header, key)?;
        if registration
            .witness
            .as_ref()
            .is_some_and(|expected| *expected != verified)
        {
            return Err(ProductError::new(
                ProductErrorKind::Verification,
                "staged REL does not match the recorded logical stream",
            ));
        }
        OpenOptions::new()
            .write(true)
            .open(candidate)
            .and_then(|file| file.sync_all())
            .map_err(io_error)?;
        if from_stage {
            fs::hard_link(&stage, &destination).map_err(io_error)?;
            sync_owner_directory(&self.directory.join("owners"))?;
        }
        self.keys
            .install_owner(registration.header, &verified)
            .map_err(custody_error)?;
        // A failed cleanup keeps an encrypted hard link to the same owner.
        let _ = fs::remove_file(stage);
        Ok(())
    }

    pub(super) fn stage_path(&self, owner: OwnerId) -> PathBuf {
        self.directory
            .join("owners")
            .join(format!("{owner}.staged"))
    }
}

pub(super) fn lock_service_directory(directory: &Path) -> Result<File, ProductError> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join(".governing-service.lock"))
        .map_err(io_error)?;
    file.try_lock().map_err(|_| {
        ProductError::new(
            ProductErrorKind::Conflict,
            "a governing service already holds this profile directory",
        )
    })?;
    Ok(file)
}

fn sync_owner_directory(directory: &Path) -> Result<(), ProductError> {
    #[cfg(unix)]
    File::open(directory)
        .and_then(|file| file.sync_all())
        .map_err(io_error)?;
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}
