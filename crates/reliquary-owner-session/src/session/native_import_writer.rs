//! Exclusive native import epoch mutation and source publication.
use super::*;

impl RelWriter {
    /// Durably open or resume the one REL import epoch. The marker captures
    /// only clocks owned by this runtime; unavailable legacy clock domains are
    /// explicit `None` values in format 2.
    pub fn start_native_import(
        &mut self,
        import_key: &str,
        source_namespace: &str,
        source_format: &str,
        started_at_ns: i64,
    ) -> Result<ImportEpochStatus, OwnerSessionError> {
        if self.session.write_poisoned {
            return Err(OwnerSessionError::Record(
                "owner session requires reopen after an uncertain write".into(),
            ));
        }
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::Record(
                "REL owner session is stale; reopen before native import".into(),
            ));
        }
        if started_at_ns < 0 {
            return Err(OwnerSessionError::Record(
                "native import start time must be nonnegative".into(),
            ));
        }
        let id = import_id(self.session.owner_id, import_key);
        if let Some(status) = self.session.imports.status(&id) {
            let start = match &status {
                ImportEpochStatus::Open(start) | ImportEpochStatus::Completed { start, .. } => {
                    start
                }
            };
            if start.format_version == 1 {
                return Err(OwnerSessionError::Record(
                    "legacy import epoch is retained for fencing and cannot be resumed by the current clock contract".into(),
                ));
            }
            if start.import_key != import_key
                || start.source_namespace != source_namespace
                || start.source_format != source_format
            {
                return Err(OwnerSessionError::Record(
                    "native import retry conflicts with its durable identity".into(),
                ));
            }
            return Ok(status);
        }
        if self.session.imports.open_epoch().is_some() {
            return Err(OwnerSessionError::Record(
                "another native import epoch is open".into(),
            ));
        }
        // A non-closable source staged behind a parked file batch could
        // neither process ahead of it nor release its own ingest lock.
        if self.session.imports.has_parked()
            && !crate::records::import::archive_close_supported_format(source_format)
        {
            return Err(OwnerSessionError::Record(
                "resume the archive-closed batches before staging this source format".into(),
            ));
        }
        let start = ImportStart {
            format_version: 2,
            owner_uuid: self.session.owner_id,
            import_id: id,
            import_key: import_key.to_owned(),
            source_namespace: source_namespace.to_owned(),
            source_format: source_format.to_owned(),
            started_at_ns,
            pre: ImportWatermarks {
                global_version: self.container.latest_version(),
                archive_version: Some(self.session.archive.archive_version()),
                memory_version: self.session.common.memories.memory_version(),
                entity_version: None,
                relationship_version: None,
                graph_version: self.session.common.graph.graph_version(),
                memory_graph_version: None,
                vector_version: Some(self.session.generations.vector_version()),
            },
        };
        if let Err(error) = self
            .session
            .imports
            .append_start(&mut self.container, start.clone())
        {
            self.session.write_poisoned = true;
            return Err(OwnerSessionError::Record(error));
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        Ok(ImportEpochStatus::Open(start))
    }

    /// Authorize Archive-only derivation after source staging, before settlement.
    /// This uses the accepted owner cut without binding the semantic work plan.
    pub fn validate_native_import_archive_publication(
        &self,
        import_id: &str,
    ) -> Result<(), OwnerSessionError> {
        self.ensure_import_scope(import_id)?;
        self.require_import_processing_order(import_id)?;
        let start = self.session.imports.open_epoch().expect("scope checked");
        let key = decode_import_key(&start.import_key)
            .ok_or_else(|| OwnerSessionError::Record("invalid native import key".into()))?;
        let accepted = self
            .session
            .archive
            .import_receipt_identity(&key)
            .is_some_and(|receipt| {
                receipt.owner_uuid == self.session.owner_id
                    && receipt.source_digest == key
                    && receipt.source_namespace == start.source_namespace
                    && receipt.source_format == start.source_format
            });
        if !accepted {
            return Err(OwnerSessionError::Record(
                "Archive vector publication requires a staged import receipt".into(),
            ));
        }
        Ok(())
    }

    /// Admit one prepared import turn and advance its named native branch.
    /// The epoch ID is required on every scoped mutation; ordinary writers
    /// remain fenced until a completion coordinator settles the epoch.
    pub fn accept_native_import_turn(
        &mut self,
        import_id: &str,
        input: reliquary_archive::TurnInput,
        branch: reliquary_archive::Branch,
    ) -> Result<reliquary_archive::Node, OwnerSessionError> {
        self.ensure_import_scope(import_id)?;
        self.accept_scoped_turn_and_advance_branch(input, branch)
    }

    /// Publish one source-keyed Echo event before the source receipt closes staging.
    pub fn accept_native_import_echo(
        &mut self,
        import_id: &str,
        event: reliquary_archive::EchoEvent,
    ) -> Result<(), OwnerSessionError> {
        use reliquary_archive::EchoEventKind;
        self.ensure_import_scope(import_id)?;
        let start = self
            .session
            .imports
            .open_epoch()
            .expect("checked import scope");
        let key = decode_import_key(&start.import_key).ok_or_else(|| {
            OwnerSessionError::Record("native import epoch has an invalid import key".into())
        })?;
        let hermes = start.source_format == reliquary_archive::HERMES_COPIED_SOURCE_FORMAT;
        let chatgpt = start.source_format == "chatgpt-mapping-text-v1";
        let approved_kind = if chatgpt {
            approved_chatgpt_echo(&event)
        } else {
            match event.kind {
                EchoEventKind::ReasoningSummary
                | EchoEventKind::ToolCall
                | EchoEventKind::ToolResult => true,
                EchoEventKind::ActivityStarted | EchoEventKind::ActivityCompleted => {
                    event.correlation_id.as_deref() == Some(crate::model::HERMES_MODEL_ROUND_ECHO)
                        && event.content.is_empty()
                }
                _ => false,
            }
        };
        if !(hermes || chatgpt)
            || self.session.native_import_receipt_digest(&key).is_some()
            || !start.pre.archive_version.is_some_and(|prior| {
                self.session
                    .archive
                    .node_archive_version(&event.conversation_id, &event.message_id)
                    .is_some_and(|version| version > prior)
            })
            || !approved_kind
        {
            return Err(OwnerSessionError::Record(
                "Echo evidence requires an open supported source import and its accepted source message".into(),
            ));
        }
        if let Err(error) = self.session.echo.put(&mut self.container, event) {
            if matches!(error, reliquary_archive::EchoError::Container(_)) {
                self.session.write_poisoned = true;
            }
            return Err(OwnerSessionError::Record(error.to_string()));
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        Ok(())
    }

    /// Recover supported Echo from a byte-identical legacy ChatGPT source
    /// after its exact text receipt was validated by Application. Never
    /// reopen the semantic epoch or admit another Archive turn.
    pub fn recover_chatgpt_import_echo(
        &mut self,
        import_id: &str,
        event: reliquary_archive::EchoEvent,
    ) -> Result<(), OwnerSessionError> {
        let start = match self.session.import_status(import_id) {
            Some(ImportEpochStatus::Open(start)) => {
                self.ensure_import_scope(import_id)?;
                start
            }
            Some(ImportEpochStatus::Completed { start, .. }) => {
                self.ensure_write_ready()?;
                start
            }
            None => return Err(OwnerSessionError::ManagementConflict),
        };
        let key =
            decode_import_key(&start.import_key).ok_or(OwnerSessionError::ManagementConflict)?;
        if start.source_format != "chatgpt-mapping-text-v1"
            || !approved_chatgpt_echo(&event)
            || self
                .session
                .archive_source_removed(&event.conversation_id, &event.message_id)
            || !start.pre.archive_version.is_some_and(|prior| {
                self.session
                    .archive
                    .node_archive_version(&event.conversation_id, &event.message_id)
                    .is_some_and(|version| version > prior)
            })
            || !self
                .session
                .native_import_receipt(&key)?
                .is_some_and(|receipt| {
                    receipt.source_namespace == start.source_namespace
                        && receipt.source_format == start.source_format
                        && receipt.conversations.iter().any(|row| {
                            row.conversation_id == event.conversation_id
                                && row.messages.iter().any(|m| {
                                    !m.deleted
                                        && m.node_id.as_deref() == Some(event.message_id.as_str())
                                })
                        })
                })
        {
            return Err(OwnerSessionError::ManagementConflict);
        }
        if let Err(error) = self.session.echo.put(&mut self.container, event) {
            if matches!(error, reliquary_archive::EchoError::Container(_)) {
                self.session.write_poisoned = true;
            }
            return Err(OwnerSessionError::Record(error.to_string()));
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        Ok(())
    }

    /// Finalize an imported source path and queue its one Archive-owned
    /// Episode at Import priority. Exact retries reuse Archive and Insomnia
    /// identities rather than creating a second queue.
    pub fn finalize_native_import_episode(
        &mut self,
        import_id: &str,
        conversation_id: &str,
        start_node_id: &str,
        end_node_id: &str,
        finalized_at_ns: i64,
    ) -> Result<reliquary_archive::EpisodeId, OwnerSessionError> {
        self.finalize_native_import_episode_with_boundary(
            import_id,
            conversation_id,
            start_node_id,
            end_node_id,
            finalized_at_ns,
            reliquary_archive::EpisodeBoundary::ImportEnd,
        )
    }

    pub fn finalize_native_import_episode_with_boundary(
        &mut self,
        import_id: &str,
        conversation_id: &str,
        start_node_id: &str,
        end_node_id: &str,
        finalized_at_ns: i64,
        boundary: reliquary_archive::EpisodeBoundary,
    ) -> Result<reliquary_archive::EpisodeId, OwnerSessionError> {
        self.ensure_import_scope(import_id)?;
        let episode_id = match self.session.archive.put_episode(
            &mut self.container,
            conversation_id,
            start_node_id,
            end_node_id,
            reliquary_archive::EpisodeOrigin::Import,
            boundary,
            finalized_at_ns,
        ) {
            Ok(id) => id,
            Err(error) => {
                if matches!(error, reliquary_archive::ArchiveError::Container(_)) {
                    self.session.write_poisoned = true;
                }
                return Err(error.into());
            }
        };
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        let work_id = WorkEpisodeId(episode_id.0);
        let episode =
            self.session
                .archive
                .episode(episode_id)
                .ok_or(OwnerSessionError::Insomnia(
                    InsomniaError::UnacceptedEpisode,
                ))?;
        let order = AcceptedEpisodeOrder {
            episode_id: work_id,
            source_through_ns: episode.source_through_ns,
            conversation_id: episode.conversation_id.clone(),
            start_node_id: episode.start_node_id.clone(),
        };
        self.session.insomnia.admit_order(order.clone())?;
        if let Err(error) = self.session.insomnia.queue(
            &mut self.container,
            order,
            InsomniaPriority::Import,
            finalized_at_ns,
        ) {
            self.session.write_poisoned = true;
            return Err(error.into());
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        Ok(episode_id)
    }

    /// Persist the Archive-owned source mapping after all referenced native
    /// records have been accepted. Retrying the same mapping is a no-op.
    pub fn commit_native_import_receipt(
        &mut self,
        import_id: &str,
        receipt: crate::model::ImportReceipt,
    ) -> Result<crate::model::ImportReceipt, OwnerSessionError> {
        self.ensure_import_scope(import_id)?;
        let start = self
            .session
            .imports
            .open_epoch()
            .expect("scope check requires an open import epoch");
        let expected_key = decode_import_key(&start.import_key).ok_or_else(|| {
            OwnerSessionError::Record("native import epoch has an invalid import key".into())
        })?;
        if receipt.owner_uuid != self.session.owner_id
            || receipt.import_key != expected_key
            || receipt.source_digest != expected_key
            || receipt.source_namespace != start.source_namespace
            || receipt.source_format != start.source_format
        {
            return Err(OwnerSessionError::Record(
                "native import receipt does not match its open durable epoch".into(),
            ));
        }
        match self
            .session
            .archive
            .put_import_receipt(&mut self.container, receipt)
        {
            Ok(receipt) => {
                self.session.writer_lease_proof = self.container.writer_lease_proof();
                Ok(receipt)
            }
            Err(error) => {
                if matches!(error, reliquary_archive::ArchiveError::Container(_)) {
                    self.session.write_poisoned = true;
                }
                Err(error.into())
            }
        }
    }

    pub(crate) fn ensure_import_scope(&self, import_id: &str) -> Result<(), OwnerSessionError> {
        if self.session.write_poisoned {
            return Err(OwnerSessionError::Record(
                "owner session requires reopen after an uncertain write".into(),
            ));
        }
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::Record(
                "REL owner session is stale; reopen before native import mutation".into(),
            ));
        }
        if self.session.imports.settlement(import_id).is_some()
            || self
                .session
                .has_native_import_historical_freshness(import_id)
        {
            return Err(OwnerSessionError::Record(
                "import is sealed by a durable Freshness settlement".into(),
            ));
        }
        if !self.session.imports.open_epoch().is_some_and(|start| {
            start.import_id == import_id
                && start.format_version == 2
                && !self.session.archive.moves().iter().any(|m| {
                    m.phase == reliquary_archive::MovePhase::Depart
                        && m.transfer.work.open_import
                        && Some(m.transfer.request.head)
                            == super::decode_import_key(&start.import_key)
                })
        }) {
            return Err(OwnerSessionError::Record(
                "native import mutation is outside its open durable epoch".into(),
            ));
        }
        Ok(())
    }
}

fn approved_chatgpt_echo(event: &reliquary_archive::EchoEvent) -> bool {
    use reliquary_archive::EchoEventKind;
    matches!(
        (event.kind, event.name.as_deref()),
        (
            EchoEventKind::ReasoningSummary,
            Some("chatgpt.thoughts" | "chatgpt.reasoning_recap")
        ) | (EchoEventKind::Commentary, Some("chatgpt.token_usage"))
    ) && event
        .correlation_id
        .as_deref()
        .is_some_and(|id| id.starts_with("chatgpt:"))
        && event.model_round.is_none()
}
