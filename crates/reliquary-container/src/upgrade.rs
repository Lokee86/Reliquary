use super::*;

impl Container {
    /// Create and independently verify a 2.2 copy under the original writer lease.
    /// The caller publishes the new binding only after semantic replay.
    pub fn upgrade_rel_copy(
        &self,
        path: &Path,
        key: Option<&ProtectionKey>,
    ) -> Result<Self, ContainerError> {
        check_kind(self.identity, Some(FileKind::Reliquary))?;
        if self.version != FORMAT_2_1 {
            return Err(ContainerError::UnsupportedVersion(self.version));
        }
        if self.mode != Mode::Write || self.write_blocked || self.synced_epoch != self.write_epoch {
            return Err(ContainerError::WriteRecoveryRequired);
        }
        let end = self.extent()?;
        let mut input = self.owner_stream_from(HEADER_LEN)?;
        let header = encode_header(self.identity, self.owner_id, REL_2_2);
        let candidate = match (self.protection.as_ref(), key) {
            (None, None) => {
                let mut target = Self::create_version(path, self.identity, self.owner_id, REL_2_2)?;
                io::copy(&mut input.take(end - HEADER_LEN), &mut target.file)?;
                target.file.sync_all()?;
                drop(target);
                Self::open_writer_for(path, FileKind::Reliquary, Some(self.owner_id))?
            }
            (Some(stream), Some(key)) => {
                if !stream.matches_key(key) {
                    return Err(ContainerError::ProtectionAuthentication);
                }
                let mut file = Self::create_protected_file(path)?;
                let new =
                    ProtectedStream::create(&mut file, stream.owner(), key, stream.wrapped_key())?;
                new.append_bytes(&mut file, &header)?;
                new.append(&mut file, &mut input, end - HEADER_LEN)?;
                file.sync_all()?;
                drop(file);
                Self::prepare_protected_checkpoint_open(path, true, stream.owner(), key)?
                    .finish(None)?
                    .0
            }
            _ => return Err(ContainerError::ProtectionMismatch),
        };
        self.require_extent(end)?;
        self.verify_rel_upgrade(&candidate)?;
        Ok(candidate)
    }

    /// Re-authenticate both streams during recovery. A sidecar alone cannot
    /// authorize replacing an owner with different frames or protection.
    pub fn verify_rel_upgrade(&self, candidate: &Self) -> Result<(), ContainerError> {
        check_kind(self.identity, Some(FileKind::Reliquary))?;
        if self.version != FORMAT_2_1
            || self.identity != candidate.identity
            || self.owner_id != candidate.owner_id
            || self
                .protection
                .as_ref()
                .map(|s| (s.owner(), s.wrapped_key()))
                != candidate
                    .protection
                    .as_ref()
                    .map(|s| (s.owner(), s.wrapped_key()))
        {
            return Err(ContainerError::UnstableSnapshot);
        }
        let end = self.extent()?;
        let mut hash = blake3::Hasher::new();
        hash.update(&encode_header(self.identity, self.owner_id, REL_2_2));
        let expected = self.hash_physical_bytes(HEADER_LEN, end, hash)?.finalize();
        let (checked, _) = candidate.capture_checkpoint(None)?;
        if checked.version != REL_2_2
            || checked.covered_end != end
            || checked.digest != *expected.as_bytes()
            || candidate.latest_version() != self.latest_version()
        {
            return Err(ContainerError::UnstableSnapshot);
        }
        Ok(())
    }
}
