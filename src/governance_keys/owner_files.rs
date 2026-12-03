use super::*;
use reliquary_owner_session::ProtectedCopyWitness;

pub(crate) struct OwnerFile {
    pub(crate) header: ProtectedOwner,
    pub(crate) witness: Option<ProtectedCopyWitness>,
    pub(crate) installed: bool,
}

impl ProfileKeys {
    /// Reserve the owner before creating its staged protected file.
    pub(crate) fn stage_owner(
        &self,
        header: ProtectedOwner,
        witness: Option<&ProtectedCopyWitness>,
    ) -> Result<(), KeyCustodyError> {
        if header.profile_id != self.profile {
            return Err(KeyCustodyError::ProfileMismatch);
        }
        let witness = encode_witness(witness)?;
        let mut connection = self.connect(false)?;
        let txn = immediate(&mut connection)?;
        txn.execute(
            "INSERT INTO owner_file (owner_id, key_id, witness, installed)
             SELECT owner_id, key_id, ?3, 0 FROM owner_key
             WHERE owner_id = ?1 AND key_id = ?2",
            params![header.owner_id, header.key_id, witness],
        )
        .and_then(|inserted| {
            if inserted == 1 {
                Ok(())
            } else {
                Err(rusqlite::Error::QueryReturnedNoRows)
            }
        })?;
        txn.commit()?;
        Ok(())
    }

    pub(crate) fn owner_file(&self, owner_id: Id) -> Result<Option<OwnerFile>, KeyCustodyError> {
        let connection = self.connect(false)?;
        Ok(connection
            .query_row(
                "SELECT key_id, witness, installed FROM owner_file WHERE owner_id = ?1",
                [owner_id],
                |row| {
                    let witness: Option<Vec<u8>> = row.get(1)?;
                    let witness = witness
                        .as_deref()
                        .map(serde_json::from_slice)
                        .transpose()
                        .map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(
                                1,
                                rusqlite::types::Type::Blob,
                                Box::new(error),
                            )
                        })?;
                    Ok(OwnerFile {
                        header: ProtectedOwner {
                            profile_id: self.profile,
                            owner_id,
                            key_id: row.get(0)?,
                        },
                        witness,
                        installed: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    pub(crate) fn install_owner(
        &self,
        header: ProtectedOwner,
        witness: &ProtectedCopyWitness,
    ) -> Result<(), KeyCustodyError> {
        if header.profile_id != self.profile || header.owner_id != witness.owner_id {
            return Err(KeyCustodyError::ProfileMismatch);
        }
        let mut connection = self.connect(false)?;
        let txn = immediate(&mut connection)?;
        let witness = encode_witness(Some(witness))?;
        let replaced = txn.execute(
            "UPDATE owner_file SET witness = ?3, installed = 1
             WHERE owner_id = ?1 AND key_id = ?2
               AND installed = 0 AND (witness IS NULL OR witness = ?3)",
            params![header.owner_id, header.key_id, witness],
        )?;
        if replaced != 1 {
            return Err(KeyCustodyError::InvalidCatalog);
        }
        txn.commit()?;
        Ok(())
    }
}

fn encode_witness(
    witness: Option<&ProtectedCopyWitness>,
) -> Result<Option<Vec<u8>>, KeyCustodyError> {
    witness
        .map(serde_json::to_vec)
        .transpose()
        .map_err(|_| KeyCustodyError::InvalidCatalog)
}
