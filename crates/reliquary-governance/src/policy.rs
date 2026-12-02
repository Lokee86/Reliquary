use crate::types::{IdentityBinding, PermissionDomain};
use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize, Serialize)]
pub(crate) struct Policy {
    profile: ProfileId,
    owner: MemberId,
    trusted_issuers: BTreeSet<String>,
    teams_enabled: bool,
    teams_epoch: u64,
    fine_grained_reads: bool,
    members: BTreeMap<MemberId, Member>,
    rels: BTreeSet<RelOwnerId>,
    scopes: BTreeMap<ScopeId, ScopeDefinition>,
    retired_scopes: BTreeSet<ScopeId>,
    roles: BTreeMap<RoleId, RoleDefinition>,
    retired_roles: BTreeSet<RoleId>,
    assignments: BTreeSet<Assignment>,
    delegations: BTreeMap<MemberId, BTreeMap<ScopeId, DelegationLimit>>,
}

#[derive(Deserialize, Serialize)]
struct Member {
    registration: MemberRegistration,
    identities: BTreeSet<IdentityBinding>,
    epoch: u64,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct DelegationCheck {
    action: Permission,
    role: RoleId,
    scopes: BTreeSet<ScopeId>,
    before: Option<RoleAuthority>,
    after: Option<RoleAuthority>,
}

#[derive(Deserialize, Serialize)]
struct RoleAuthority {
    tier: u16,
    permissions: BTreeSet<Permission>,
}

impl From<&RoleDefinition> for RoleAuthority {
    fn from(role: &RoleDefinition) -> Self {
        Self {
            tier: role.tier,
            permissions: role.permissions.clone(),
        }
    }
}

impl Member {
    fn new(source: MembershipSource, identity: IdentityBinding) -> Self {
        Self {
            registration: MemberRegistration {
                source,
                phy: None,
                revoked: false,
            },
            identities: BTreeSet::from([identity]),
            epoch: 0,
        }
    }

    fn advance_epoch(&mut self) -> Result<(), PolicyError> {
        self.epoch = self
            .epoch
            .checked_add(1)
            .ok_or(PolicyError::RevisionExhausted)?;
        Ok(())
    }
}

impl Policy {
    pub(crate) fn initialize(config: ProfileConfig) -> Result<Self, PolicyError> {
        if config
            .trusted_issuers
            .iter()
            .any(|issuer| !valid_text(issuer, 2048))
        {
            return Err(PolicyError::Invalid("invalid configured issuer"));
        }
        let mut policy = Self {
            profile: config.id,
            owner: config.owner,
            trusted_issuers: config.trusted_issuers,
            teams_enabled: config.teams_enabled,
            teams_epoch: 0,
            fine_grained_reads: false,
            members: BTreeMap::new(),
            rels: BTreeSet::new(),
            scopes: BTreeMap::new(),
            retired_scopes: BTreeSet::new(),
            roles: BTreeMap::new(),
            retired_roles: BTreeSet::new(),
            assignments: BTreeSet::new(),
            delegations: BTreeMap::new(),
        };
        policy.check_new_identity(&config.owner_identity.0)?;
        policy.members.insert(
            config.owner,
            Member::new(MembershipSource::Standalone, config.owner_identity.0),
        );
        Ok(policy)
    }

    pub(crate) fn profile(&self) -> ProfileId {
        self.profile
    }

    pub(crate) fn owner(&self) -> MemberId {
        self.owner
    }

    pub(crate) fn resolve(
        &self,
        identity: &VerifiedIdentity,
        phy: Option<PhyOwnerId>,
        require_registration: bool,
        via_teams: bool,
    ) -> Result<PolicyActor, PolicyError> {
        self.check_identity_claims(&identity.0)?;
        let (member, data) = self.find_identity(&identity.0).ok_or(PolicyError::Denied)?;
        let phy = if require_registration {
            Some(data.registration.phy.ok_or(PolicyError::Denied)?)
        } else {
            phy
        };
        let actor = PolicyActor {
            profile: self.profile,
            member,
            phy,
            epoch: data.epoch,
            teams_epoch: (via_teams || data.registration.source == MembershipSource::Teams)
                .then_some(self.teams_epoch),
            recovery: false,
        };
        self.check_actor(&actor)?;
        Ok(actor)
    }

    pub(crate) fn check_actor(&self, actor: &PolicyActor) -> Result<(), PolicyError> {
        if actor.profile != self.profile {
            return Err(PolicyError::Denied);
        }
        if actor.recovery {
            return self.require_owner(actor);
        }
        let data = self.members.get(&actor.member).ok_or(PolicyError::Denied)?;
        let registration = &data.registration;
        if registration.revoked
            || actor
                .teams_epoch
                .is_some_and(|epoch| !self.teams_enabled || epoch != self.teams_epoch)
            || actor.epoch != data.epoch
            || actor.phy.is_some() && actor.phy != registration.phy
        {
            return Err(PolicyError::Denied);
        }
        Ok(())
    }

    pub(crate) fn require_owner(&self, actor: &PolicyActor) -> Result<(), PolicyError> {
        if actor.member != self.owner || actor.profile != self.profile {
            return Err(PolicyError::Denied);
        }
        Ok(())
    }

    pub(crate) fn authorize(
        &self,
        actor: &PolicyActor,
        requests: &[AccessRequest],
    ) -> Result<(), PolicyError> {
        self.check_actor(actor)?;
        if requests.is_empty()
            || requests
                .iter()
                .any(|request| !self.permits(actor, *request))
        {
            return Err(PolicyError::Denied);
        }
        Ok(())
    }

    fn permits(&self, actor: &PolicyActor, request: AccessRequest) -> bool {
        if actor.recovery {
            return false;
        }
        let (scope, permission) = match request {
            AccessRequest::Scope { scope, permission }
                if permission.domain() == PermissionDomain::Scope =>
            {
                (scope, permission)
            }
            AccessRequest::Rel {
                scope,
                owner,
                permission,
            } if permission.domain() == PermissionDomain::Rel
                && actor.phy.is_some()
                && self.rels.contains(&owner)
                && self
                    .scopes
                    .get(&scope)
                    .is_some_and(|target| target.rels.contains(&owner)) =>
            {
                (scope, permission)
            }
            AccessRequest::Phy { owner, permission } => {
                return permission.domain() == PermissionDomain::Phy && actor.phy == Some(owner);
            }
            _ => return false,
        };
        self.scopes.contains_key(&scope)
            && (actor.member == self.owner || self.member_grants(actor.member, scope, permission))
    }

    pub(crate) fn authorized_rel_scopes(
        &self,
        actor: &PolicyActor,
        owner: RelOwnerId,
        permission: Permission,
    ) -> Result<BTreeSet<ScopeId>, PolicyError> {
        self.check_actor(actor)?;
        Ok(self
            .scopes
            .keys()
            .copied()
            .filter(|scope| {
                self.permits(
                    actor,
                    AccessRequest::Rel {
                        scope: *scope,
                        owner,
                        permission,
                    },
                )
            })
            .collect())
    }

    pub(crate) fn snapshot(&self, revision: PolicyRevision) -> PolicySnapshot {
        PolicySnapshot {
            revision,
            owner: self.owner,
            teams_enabled: self.teams_enabled,
            fine_grained_reads: self.fine_grained_reads,
            members: self
                .members
                .iter()
                .map(|(id, member)| (*id, member.registration.clone()))
                .collect(),
            rels: self.rels.clone(),
            scopes: self.scopes.clone(),
            roles: self.roles.clone(),
            assignments: self.assignments.clone(),
            delegations: self.delegations.clone(),
        }
    }

    pub(crate) fn scope_policy(
        &self,
        actor: &PolicyActor,
        scope: ScopeId,
        revision: PolicyRevision,
    ) -> Result<ScopePolicy, PolicyError> {
        self.check_actor(actor)?;
        let limit = self
            .delegations
            .get(&actor.member)
            .and_then(|scopes| scopes.get(&scope));
        let admin = [
            Permission::CreateRoles,
            Permission::EditRoles,
            Permission::AssignRoles,
        ]
        .into_iter()
        .any(|permission| self.member_grants(actor.member, scope, permission));
        if actor.member != self.owner && !(limit.is_some() && admin) {
            return Err(PolicyError::Denied);
        }
        let mut roles: BTreeMap<_, _> = self
            .roles
            .iter()
            .filter(|(_, role)| role.scopes.contains(&scope))
            .map(|(id, role)| (*id, role.clone()))
            .collect();
        if actor.member != self.owner {
            for role in roles.values_mut() {
                role.scopes.retain(|id| *id == scope);
            }
        }
        Ok(ScopePolicy {
            revision,
            definition: self.scopes.get(&scope).ok_or(PolicyError::Denied)?.clone(),
            roles,
            assignments: self
                .assignments
                .iter()
                .filter(|assignment| assignment.scope == scope)
                .copied()
                .collect(),
            delegation: limit.cloned(),
        })
    }

    fn find_identity(&self, identity: &IdentityBinding) -> Option<(MemberId, &Member)> {
        self.members
            .iter()
            .find(|(_, member)| member.identities.contains(identity))
            .map(|(id, member)| (*id, member))
    }

    fn check_identity_claims(&self, identity: &IdentityBinding) -> Result<(), PolicyError> {
        if !self.trusted_issuers.contains(&identity.issuer) || !valid_text(&identity.subject, 2048)
        {
            return Err(PolicyError::Denied);
        }
        Ok(())
    }

    fn check_new_identity(&self, identity: &IdentityBinding) -> Result<(), PolicyError> {
        self.check_identity_claims(identity)?;
        if self.find_identity(identity).is_some() {
            return Err(PolicyError::Invalid("identity already bound"));
        }
        Ok(())
    }

    fn roles_for(&self, member: MemberId, scope: ScopeId) -> impl Iterator<Item = &RoleDefinition> {
        self.assignments
            .iter()
            .filter(move |assignment| assignment.member == member && assignment.scope == scope)
            .filter_map(|assignment| self.roles.get(&assignment.role))
    }

    fn member_grants(&self, member: MemberId, scope: ScopeId, permission: Permission) -> bool {
        self.roles_for(member, scope).any(|role| {
            role.permissions
                .iter()
                .any(|grant| grant.grants(permission, self.fine_grained_reads))
        })
    }

    fn member_authority(&self, member: MemberId) -> BTreeMap<ScopeId, BTreeSet<Permission>> {
        self.assignments
            .iter()
            .filter(|assignment| assignment.member == member)
            .fold(BTreeMap::new(), |mut scopes, assignment| {
                if let Some(role) = self.roles.get(&assignment.role) {
                    scopes
                        .entry(assignment.scope)
                        .or_default()
                        .extend(&role.permissions);
                }
                scopes
            })
    }

    fn member_assignments(&self, member: MemberId) -> BTreeSet<Assignment> {
        self.assignments
            .iter()
            .filter(|assignment| assignment.member == member)
            .copied()
            .collect()
    }

    pub(crate) fn check_delegation(
        &self,
        actor: &PolicyActor,
        check: &DelegationCheck,
    ) -> Result<(), PolicyError> {
        if actor.member == self.owner {
            return Ok(());
        }
        if matches!(check.action, Permission::EditRoles)
            && self.assignments.iter().any(|assignment| {
                assignment.member == actor.member && assignment.role == check.role
            })
        {
            return Err(PolicyError::Denied);
        }
        let delegates = self
            .delegations
            .get(&actor.member)
            .ok_or(PolicyError::Denied)?;
        let current_role = self.roles.get(&check.role).map(RoleAuthority::from);
        let applicable = || {
            [
                check.before.as_ref(),
                check.after.as_ref(),
                current_role.as_ref(),
            ]
            .into_iter()
            .flatten()
        };
        for scope in &check.scopes {
            let limit = delegates.get(scope).ok_or(PolicyError::Denied)?;
            let tier = self
                .roles_for(actor.member, *scope)
                .filter(|role| role.permissions.contains(&check.action))
                .map(|role| role.tier)
                .max()
                .ok_or(PolicyError::Denied)?
                .min(limit.exclusive_tier);
            if applicable().any(|role| role.tier >= tier) {
                return Err(PolicyError::Denied);
            }
            let allowed = match &limit.roles {
                RoleLimit::Roles(ids) => {
                    ids.contains(&check.role)
                        && check.before.as_ref().is_some_and(|before| {
                            check.after.as_ref().is_none_or(|after| {
                                after.permissions.is_subset(&before.permissions)
                            })
                        })
                }
                RoleLimit::Permissions(permissions) => {
                    applicable().all(|role| role.permissions.is_subset(permissions))
                }
            };
            if !allowed {
                return Err(PolicyError::Denied);
            }
        }
        Ok(())
    }

    pub(crate) fn apply_changes(
        &mut self,
        actor: &PolicyActor,
        changes: &[PolicyChange],
    ) -> Result<(Vec<AuditedChange>, Vec<DelegationCheck>), PolicyError> {
        if changes.is_empty() {
            return Err(PolicyError::Invalid("empty policy save"));
        }
        let owner = actor.member == self.owner;
        let assignments = self.member_assignments(actor.member);
        let authority = self.member_authority(actor.member);
        let mut audit = Vec::with_capacity(changes.len());
        let mut checks = Vec::new();
        for change in changes {
            if let Some(check) = self.delegation_check(actor, change)? {
                self.check_delegation(actor, &check)?;
                checks.push(check);
            } else if !owner {
                return Err(PolicyError::Denied);
            }
            audit.push(self.apply_change(change)?);
            if !owner
                && (assignments != self.member_assignments(actor.member)
                    || authority != self.member_authority(actor.member))
            {
                return Err(PolicyError::Denied);
            }
        }
        self.validate_references()?;
        Ok((audit, checks))
    }

    fn delegation_check(
        &self,
        actor: &PolicyActor,
        change: &PolicyChange,
    ) -> Result<Option<DelegationCheck>, PolicyError> {
        let check = match change {
            PolicyChange::CreateRole { role, definition } => DelegationCheck {
                action: Permission::CreateRoles,
                role: *role,
                scopes: definition.scopes.clone(),
                before: None,
                after: Some(definition.into()),
            },
            PolicyChange::EditRole { role, definition } => {
                let before = self.role(role)?;
                DelegationCheck {
                    action: Permission::EditRoles,
                    role: *role,
                    scopes: before.scopes.union(&definition.scopes).copied().collect(),
                    before: Some(before.into()),
                    after: Some(definition.into()),
                }
            }
            PolicyChange::RetireRole { role } => {
                let before = self.role(role)?;
                DelegationCheck {
                    action: Permission::EditRoles,
                    role: *role,
                    scopes: before.scopes.clone(),
                    before: Some(before.into()),
                    after: None,
                }
            }
            PolicyChange::AssignRole(assignment) | PolicyChange::RevokeAssignment(assignment) => {
                if actor.member != self.owner && assignment.member == actor.member {
                    return Err(PolicyError::Denied);
                }
                DelegationCheck {
                    action: Permission::AssignRoles,
                    role: assignment.role,
                    scopes: BTreeSet::from([assignment.scope]),
                    before: Some(self.role(&assignment.role)?.into()),
                    after: None,
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(check))
    }

    fn role(&self, id: &RoleId) -> Result<&RoleDefinition, PolicyError> {
        self.roles
            .get(id)
            .ok_or(PolicyError::Invalid("unknown or retired role"))
    }

    fn member_mut(&mut self, id: &MemberId) -> Result<&mut Member, PolicyError> {
        self.members
            .get_mut(id)
            .ok_or(PolicyError::Invalid("unknown member"))
    }

    fn apply_change(&mut self, change: &PolicyChange) -> Result<AuditedChange, PolicyError> {
        let mut audit = AuditedChange {
            kind: ChangeKind::AddMember,
            member: None,
            phy: None,
            rel: None,
            role: None,
            scopes: BTreeSet::new(),
        };
        audit.kind = match change {
            PolicyChange::AddMember {
                member,
                source,
                identity,
            } => {
                if self.members.contains_key(member) {
                    return Err(PolicyError::Invalid("member ID is already in use"));
                }
                self.check_new_identity(&identity.0)?;
                self.members
                    .insert(*member, Member::new(*source, identity.0.clone()));
                audit.member = Some(*member);
                ChangeKind::AddMember
            }
            PolicyChange::LinkIdentity { member, identity } => {
                self.check_new_identity(&identity.0)?;
                let data = self.member_mut(member)?;
                if data.registration.revoked {
                    return Err(PolicyError::Invalid("member is revoked"));
                }
                data.identities.insert(identity.0.clone());
                audit.member = Some(*member);
                ChangeKind::LinkIdentity
            }
            PolicyChange::RevokeMember { member } => {
                if *member == self.owner {
                    return Err(PolicyError::Invalid("profile owner cannot be revoked"));
                }
                let data = self.member_mut(member)?;
                data.registration.revoked = true;
                data.advance_epoch()?;
                audit.scopes.extend(
                    self.member_assignments(*member)
                        .iter()
                        .map(|assignment| assignment.scope),
                );
                if let Some(delegations) = self.delegations.remove(member) {
                    audit.scopes.extend(delegations.keys());
                }
                self.assignments
                    .retain(|assignment| assignment.member != *member);
                audit.member = Some(*member);
                ChangeKind::RevokeMember
            }
            PolicyChange::RegisterPhy { member, owner } => {
                if self
                    .members
                    .iter()
                    .any(|(id, data)| id != member && data.registration.phy == Some(*owner))
                {
                    return Err(PolicyError::Invalid(
                        "PHY is already registered to another member",
                    ));
                }
                let data = self.member_mut(member)?;
                if data.registration.revoked {
                    return Err(PolicyError::Invalid("member is revoked"));
                }
                if data.registration.phy != Some(*owner) {
                    data.registration.phy = Some(*owner);
                    data.advance_epoch()?;
                }
                audit.member = Some(*member);
                audit.phy = Some(*owner);
                ChangeKind::RegisterPhy
            }
            PolicyChange::WithdrawPhy { member } => {
                let data = self.member_mut(member)?;
                audit.phy = data.registration.phy.take();
                if audit.phy.is_some() {
                    data.advance_epoch()?;
                }
                audit.member = Some(*member);
                ChangeKind::WithdrawPhy
            }
            PolicyChange::RegisterRel { owner } => {
                if !self.rels.insert(*owner) {
                    return Err(PolicyError::Invalid("REL is already registered"));
                }
                audit.rel = Some(*owner);
                ChangeKind::RegisterRel
            }
            PolicyChange::WithdrawRel { owner } => {
                if !self.rels.remove(owner) {
                    return Err(PolicyError::Invalid("unknown REL"));
                }
                for (id, scope) in &mut self.scopes {
                    if scope.rels.remove(owner) {
                        audit.scopes.insert(*id);
                    }
                }
                audit.rel = Some(*owner);
                ChangeKind::WithdrawRel
            }
            PolicyChange::SetScope { scope, definition } => {
                if self.retired_scopes.contains(scope) || !valid_text(&definition.name, 256) {
                    return Err(PolicyError::Invalid("invalid or retired scope"));
                }
                self.scopes.insert(*scope, definition.clone());
                audit.scopes.insert(*scope);
                ChangeKind::SetScope
            }
            PolicyChange::RemoveScope { scope } => {
                if self.scopes.remove(scope).is_none() {
                    return Err(PolicyError::Invalid("unknown scope"));
                }
                self.retired_scopes.insert(*scope);
                audit.scopes.insert(*scope);
                ChangeKind::RemoveScope
            }
            PolicyChange::CreateRole { role, definition } => {
                if self.roles.contains_key(role) || self.retired_roles.contains(role) {
                    return Err(PolicyError::Invalid("role ID is already in use"));
                }
                self.validate_role(definition)?;
                self.roles.insert(*role, definition.clone());
                audit.role = Some(*role);
                audit.scopes = definition.scopes.clone();
                ChangeKind::CreateRole
            }
            PolicyChange::EditRole { role, definition } => {
                self.validate_role(definition)?;
                audit.scopes = self
                    .role(role)?
                    .scopes
                    .union(&definition.scopes)
                    .copied()
                    .collect();
                self.roles.insert(*role, definition.clone());
                audit.role = Some(*role);
                ChangeKind::EditRole
            }
            PolicyChange::RetireRole { role } => {
                audit.scopes = self.role(role)?.scopes.clone();
                self.roles.remove(role);
                self.retired_roles.insert(*role);
                self.assignments
                    .retain(|assignment| assignment.role != *role);
                audit.role = Some(*role);
                ChangeKind::RetireRole
            }
            PolicyChange::AssignRole(assignment) => {
                let active = self
                    .members
                    .get(&assignment.member)
                    .is_some_and(|data| !data.registration.revoked);
                if !active
                    || !self
                        .role(&assignment.role)?
                        .scopes
                        .contains(&assignment.scope)
                    || !self.assignments.insert(*assignment)
                {
                    return Err(PolicyError::Invalid("invalid or duplicate assignment"));
                }
                audit.member = Some(assignment.member);
                audit.role = Some(assignment.role);
                audit.scopes.insert(assignment.scope);
                ChangeKind::AssignRole
            }
            PolicyChange::RevokeAssignment(assignment) => {
                if !self.assignments.remove(assignment) {
                    return Err(PolicyError::Invalid("assignment does not exist"));
                }
                audit.member = Some(assignment.member);
                audit.role = Some(assignment.role);
                audit.scopes.insert(assignment.scope);
                ChangeKind::RevokeAssignment
            }
            PolicyChange::SetDelegation {
                member,
                scope,
                limit,
            } => {
                if let Some(limit) = limit {
                    if !self
                        .members
                        .get(member)
                        .is_some_and(|data| !data.registration.revoked)
                        || !self.scopes.contains_key(scope)
                    {
                        return Err(PolicyError::Invalid("invalid delegation target"));
                    }
                    if let RoleLimit::Roles(roles) = &limit.roles {
                        for id in roles {
                            if !self.role(id)?.scopes.contains(scope) {
                                return Err(PolicyError::Invalid(
                                    "delegated role is unavailable in scope",
                                ));
                            }
                        }
                    }
                    self.delegations
                        .entry(*member)
                        .or_default()
                        .insert(*scope, limit.clone());
                } else if let Some(scopes) = self.delegations.get_mut(member) {
                    scopes.remove(scope);
                    if scopes.is_empty() {
                        self.delegations.remove(member);
                    }
                }
                audit.member = Some(*member);
                audit.scopes.insert(*scope);
                ChangeKind::SetDelegation
            }
            PolicyChange::SetTeamsEnabled(enabled) => {
                if self.teams_enabled != *enabled {
                    self.teams_epoch = self
                        .teams_epoch
                        .checked_add(1)
                        .ok_or(PolicyError::RevisionExhausted)?;
                    self.teams_enabled = *enabled;
                    audit.scopes.extend(self.scopes.keys());
                }
                ChangeKind::SetTeamsEnabled
            }
            PolicyChange::SetFineGrainedReads(enabled) => {
                self.fine_grained_reads = *enabled;
                audit.scopes.extend(self.scopes.keys());
                ChangeKind::SetFineGrainedReads
            }
        };
        Ok(audit)
    }

    fn validate_role(&self, role: &RoleDefinition) -> Result<(), PolicyError> {
        if !valid_text(&role.name, 256)
            || role.scopes.is_empty()
            || role
                .scopes
                .iter()
                .any(|scope| !self.scopes.contains_key(scope))
            || role
                .permissions
                .iter()
                .any(|permission| permission.domain() == PermissionDomain::Phy)
        {
            return Err(PolicyError::Invalid("invalid role definition"));
        }
        Ok(())
    }

    fn validate_references(&self) -> Result<(), PolicyError> {
        if self
            .scopes
            .values()
            .any(|scope| !scope.rels.is_subset(&self.rels))
            || self.roles.values().any(|role| {
                role.scopes
                    .iter()
                    .any(|scope| !self.scopes.contains_key(scope))
            })
            || self
                .delegations
                .values()
                .any(|limits| limits.keys().any(|scope| !self.scopes.contains_key(scope)))
            || self.assignments.iter().any(|assignment| {
                self.roles
                    .get(&assignment.role)
                    .is_none_or(|role| !role.scopes.contains(&assignment.scope))
            })
        {
            return Err(PolicyError::Invalid(
                "policy contains an unresolved owner, scope or assignment",
            ));
        }
        Ok(())
    }
}

fn valid_text(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}
