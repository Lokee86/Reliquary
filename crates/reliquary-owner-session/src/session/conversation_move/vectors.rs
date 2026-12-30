//! Reuse only exact transferred inputs. Missing rows stay with normal vector publication.
use super::*;
use reliquary_vector_store::MemoryBodyId as VectorBodyId;

impl RelSession {
    pub(super) fn bind_moved_fragments(
        &self,
        t: &mut Transfer,
        nodes: &BTreeSet<String>,
    ) -> Result<(), OwnerSessionError> {
        if self.generations.current_generations().next().is_none() {
            return Ok(());
        }
        for definition in self.archive.fragment_definitions() {
            let f = &definition.fragment;
            if f.conversation_id != t.request.conversation
                || !nodes.contains(&f.start_node_id)
                || !nodes.contains(&f.end_node_id)
            {
                continue;
            }
            if let Ok(text) = self.archive.fragment_embedding_text(
                f,
                super::super::archive_vector_publication::MAX_ARCHIVE_FRAGMENT_TEXT_BYTES,
            ) {
                t.fragments
                    .push((f.id.0, Sha256::digest(text.as_bytes()).into()));
            }
        }
        t.fragments.sort_unstable();
        Ok(())
    }
}

impl RelWriter {
    pub(super) fn index_move(
        &mut self,
        source: &RelSession,
        t: &Transfer,
    ) -> Result<(), OwnerSessionError> {
        for profile in source.common.profiles.iter() {
            if self.session.common.profiles.is_retired(profile.id)
                || source.common.profiles.is_retired(profile.id)
            {
                continue;
            }
            for batch in t.memories.chunks(64) {
                let mut rows = Vec::new();
                for moved in batch {
                    let Some(record) = self
                        .session
                        .common
                        .memories
                        .record_at_cut(MemoryId(moved.destination), u64::MAX)
                    else {
                        continue;
                    };
                    if record.archived
                        || record.revision != moved.destination_revision
                        || !self.session.source_eligibility().allows(record)
                    {
                        continue;
                    }
                    let id = VectorBodyId(record.body_id.0);
                    if self
                        .session
                        .common
                        .memory_vectors
                        .location(profile.id, id)
                        .is_some()
                    {
                        continue;
                    }
                    let Some(location) = source.common.memory_vectors.location(profile.id, id)
                    else {
                        continue;
                    };
                    let info = source
                        .common
                        .memory_vectors
                        .info(location.set_id)
                        .ok_or_else(conflict)?;
                    rows.push(MemoryVectorRow {
                        memory_id: record.id,
                        revision: record.revision,
                        body_id: record.body_id,
                        vector: source
                            .common
                            .packed_vectors
                            .read_f32_row(info.packed_vector_id, location.row)?,
                    });
                }
                if !rows.is_empty() {
                    self.publish_compatibility_profile(profile.clone())?;
                    self.publish_memory_vectors(profile.id, &rows)?;
                }
            }
            // The transfer's fragment text commitments were calculated with legacy Archive redaction.
            // A different Archive input policy must regenerate these vectors from its own source.
            if profile.archive_redaction_flags() != 3
                || t.fragments.is_empty()
                || t.messages().is_empty()
            {
                continue;
            }
            let Some(generation) = source.generations.current_generation(profile.id) else {
                continue;
            };
            let mapping = source.archive_vectors.get(generation.archive_vector_id)?;
            let locations: BTreeMap<_, _> = mapping
                .fragment_ids
                .into_iter()
                .enumerate()
                .filter_map(|(i, id)| {
                    t.fragments
                        .binary_search_by_key(&id.0, |f| f.0)
                        .ok()
                        .map(|offset| (id, (i, t.fragments[offset].1)))
                })
                .collect();
            if locations.is_empty() {
                continue;
            }
            self.publish_compatibility_profile(profile.clone())?;
            let input = self.archive_vector_input(profile.id)?;
            if input.complete_current_generation() {
                continue;
            }
            let mut copied = Vec::new();
            for part in input.sources() {
                let Some(&(index, digest)) = locations.get(&part.fragment_id) else {
                    break;
                };
                if <[u8; 32]>::from(Sha256::digest(part.text.as_bytes())) != digest {
                    break;
                }
                copied.push(ArchiveVectorRow {
                    fragment_id: part.fragment_id,
                    max_archive_version: part.max_archive_version,
                    vector: source
                        .common
                        .packed_vectors
                        .read_f32_row(mapping.packed_vector_id, index as u64)?,
                });
            }
            if copied.len() == input.sources().len() {
                self.publish_archive_vector_batch(
                    self.owner_id(),
                    profile.id,
                    input.source_archive_version(),
                    &copied,
                )?;
            }
        }
        Ok(())
    }
}
