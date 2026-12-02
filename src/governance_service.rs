//! Supported owner operations for a single trusted governing service profile.

use crate::governance_handoff::{denied, policy_error};
use crate::governance_keys::{KeyCustodyError, ProfileKeys};
use crate::{
    CreateMemoryRequest, Gateway, GovernedHostAdmission, GovernedPhySession, HostCredentialBinding,
    HostHandoffChallenge, HostHandoffKey, InspectionCursor, InspectionQuery, Instance, OwnerGrant,
    OwnerId, OwnerKind, ProductError, ProductErrorKind, SignedHostHandoff, TrustedHostAdmission,
};
use reliquary_governance::{
    AccessRequest, Permission, PolicyCatalog, ProfileId, RelOwnerId, ScopeId,
};
use reliquary_owner_session::ProtectedOwner;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Mutex,
};
use uuid::Uuid;

mod storage;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct GovernedRelTarget {
    pub scope: ScopeId,
    pub owner: OwnerId,
}

impl GovernedRelTarget {
    pub(super) fn request(self, permission: Permission) -> AccessRequest {
        AccessRequest::Rel {
            scope: self.scope,
            owner: RelOwnerId::from_bytes(self.owner.as_bytes()),
            permission,
        }
    }
}

/// Operations mediated by the service. Each variant fixes its required grants.
pub enum GovernedRelOperation {
    Info,
    Inspect {
        query: InspectionQuery,
        cursor: Option<InspectionCursor>,
        limit: usize,
    },
    CreateMemory(CreateMemoryRequest),
}

impl GovernedRelOperation {
    fn permissions(&self) -> Vec<Permission> {
        use InspectionQuery::*;
        match self {
            Self::Info => vec![Permission::Browse],
            Self::Inspect { query, .. } => match query {
                Memory { .. } | MemoryHistory { .. } => vec![Permission::ReadMemory],
                Provenance { .. } => {
                    vec![
                        Permission::ReadMemory,
                        Permission::ReadArchive,
                        Permission::ReadEcho,
                    ]
                }
                Conversations | Branches { .. } | Transcript { .. } | SourceTurn { .. } => {
                    vec![Permission::ReadArchive]
                }
                _ => vec![Permission::Browse],
            },
            Self::CreateMemory(_) => vec![Permission::CreateMemory],
        }
    }

    fn run(self, instance: &Instance, owner: OwnerId) -> Result<Value, ProductError> {
        match self {
            Self::Info => encode(instance.rel_info(owner)?),
            Self::Inspect {
                query,
                cursor,
                limit,
            } => encode(instance.inspect_owner(
                owner,
                OwnerKind::Rel,
                &query,
                cursor.as_ref(),
                limit,
            )?),
            Self::CreateMemory(request) => encode(
                instance
                    .workspace_management(owner)?
                    .create_memory_with_request(request)?,
            ),
        }
    }
}

/// The trusted service keeps custody of the mounted REL, credentials and
/// private paths. Only a session issued by this service authorizes a request.
pub struct GovernedService {
    host: GovernedHostAdmission,
    catalog: PolicyCatalog,
    keys: ProfileKeys,
    gateway: Gateway,
    directory: PathBuf,
    writes: Mutex<()>,
    _lease: fs::File,
}

impl GovernedService {
    /// Open a profile using service-account-only paths and its configured host
    /// handoff key. Client requests never select the policy or key directory.
    pub fn open(
        catalog_path: impl AsRef<Path>,
        directory: impl AsRef<Path>,
        profile: ProfileId,
        handoff_key: HostHandoffKey,
    ) -> Result<Self, ProductError> {
        let directory = directory.as_ref().canonicalize().map_err(io_error)?;
        let catalog = PolicyCatalog::open(catalog_path, profile).map_err(policy_error)?;
        let keys = ProfileKeys::open(&directory, profile.as_bytes()).map_err(custody_error)?;
        Self::with_keys(directory, catalog, keys, handoff_key)
    }

    fn with_keys(
        directory: PathBuf,
        catalog: PolicyCatalog,
        keys: ProfileKeys,
        handoff_key: HostHandoffKey,
    ) -> Result<Self, ProductError> {
        let lease = storage::lock_service_directory(&directory)?;
        fs::create_dir_all(directory.join("owners")).map_err(io_error)?;
        fs::create_dir_all(directory.join("custody")).map_err(io_error)?;
        Ok(Self {
            host: GovernedHostAdmission::with_catalog(catalog.clone(), handoff_key),
            catalog,
            keys,
            gateway: Gateway::new(),
            directory,
            writes: Mutex::new(()),
            _lease: lease,
        })
    }

    pub fn profile(&self) -> ProfileId {
        self.catalog.profile()
    }

    pub fn begin_host_handoff(&self) -> Result<HostHandoffChallenge, ProductError> {
        self.host.begin()
    }

    pub fn exchange_host_handoff(
        &self,
        proof: SignedHostHandoff,
    ) -> Result<GovernedPhySession, ProductError> {
        self.host.exchange(proof)
    }

    /// Called only after the configured companion has verified the provider.
    pub(crate) fn admit_standalone(
        &self,
        identity: &reliquary_governance::VerifiedIdentity,
    ) -> Result<GovernedPhySession, ProductError> {
        self.host.admit_standalone(identity)
    }

    fn check_session(&self, session: &GovernedPhySession) -> Result<(), ProductError> {
        if !self.host.owns(session) {
            return Err(denied());
        }
        session.current_revision()?;
        Ok(())
    }

    /// Queue a result synchronously while the policy still permits it. For a
    /// mutation, the short owner write and its result share the policy fence.
    /// The publication callback must neither defer delivery nor reenter this
    /// service. Transport callbacks should enqueue onto a bounded outbox.
    pub fn operate_rel<T>(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        operation: GovernedRelOperation,
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        self.check_session(session)?;
        let requests = operation
            .permissions()
            .into_iter()
            .map(|permission| target.request(permission))
            .collect::<Vec<_>>();
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        self.ensure_mounted(target.owner)?;
        let write = matches!(operation, GovernedRelOperation::CreateMemory(_));
        let grant = if write {
            OwnerGrant::ManageRel(target.owner)
        } else {
            OwnerGrant::ViewRel(target.owner)
        };
        let instance = self.instance(session, [grant])?;
        if write {
            let _writes = self.writes.lock().map_err(|_| unavailable())?;
            self.check_session(session)?;
            self.catalog
                .with_authorized_publication(&session.actor, &requests, |_| {
                    operation.run(&instance, target.owner).map(publish)
                })
                .map_err(policy_error)?
        } else {
            let value = operation.run(&instance, target.owner)?;
            self.check_session(session)?;
            self.catalog
                .with_authorized_publication(&session.actor, &requests, |_| publish(value))
                .map_err(policy_error)
        }
    }

    fn instance(
        &self,
        session: &GovernedPhySession,
        grants: impl IntoIterator<Item = OwnerGrant>,
    ) -> Result<Instance, ProductError> {
        let token = Uuid::new_v4().to_string();
        let binding = HostCredentialBinding::new(
            format!(
                "governed:{}",
                Uuid::from_bytes(session.actor.member().as_bytes())
            ),
            &token,
            grants,
        );
        let (adapter, _) = TrustedHostAdmission::new([binding]).install(&self.gateway)?;
        adapter.authenticate_request(&token)
    }

    fn owner_path(&self, owner: OwnerId) -> PathBuf {
        self.directory.join("owners").join(format!("{owner}.rel"))
    }

    fn ensure_mounted(&self, owner: OwnerId) -> Result<(), ProductError> {
        if self
            .gateway
            .record(owner)
            .is_ok_and(|(_, kind, mounted)| kind == OwnerKind::Rel && mounted)
        {
            return Ok(());
        }
        self.mount_registered(owner)
    }
}

fn encode(value: impl Serialize) -> Result<Value, ProductError> {
    serde_json::to_value(value).map_err(|_| unavailable())
}

fn custody_error(error: KeyCustodyError) -> ProductError {
    ProductError::new(ProductErrorKind::Unavailable, error.to_string())
}

fn io_error(error: io::Error) -> ProductError {
    ProductError::new(
        ProductErrorKind::Io,
        format!("governed storage I/O failed ({})", error.kind()),
    )
}

fn locked() -> ProductError {
    ProductError::new(ProductErrorKind::Unavailable, "governed REL is locked")
}

fn unavailable() -> ProductError {
    ProductError::new(
        ProductErrorKind::Unavailable,
        "governing service is unavailable",
    )
}

#[cfg(test)]
mod tests;
