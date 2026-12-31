//! Plan verified links and lifecycle changes over the current owner cut.
use super::*;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DreamOrganizationError {
    Limit,
    MissingFact,
    ConflictingLifecycle,
}

pub fn plan_organization(
    source: MemoryId,
    decisions: &[PairDecision],
    memories: &[MemoryFact],
    relations: &[Relation],
    duplicate_groups: &BTreeMap<MemoryId, MemoryId>,
    duplicate_members: &[MemoryFact],
) -> Result<EvaluationPlan, DreamOrganizationError> {
    if memories.len() > 17 || decisions.len() > 16 {
        return Err(DreamOrganizationError::Limit);
    }
    let facts: BTreeMap<_, _> = memories.iter().map(|memory| (memory.id, memory)).collect();
    let Some(&source_fact) = facts.get(&source) else {
        return Err(DreamOrganizationError::MissingFact);
    };
    if facts.len() != memories.len()
        || decisions.iter().any(|decision| {
            !facts.contains_key(&decision.a)
                || !facts.contains_key(&decision.b)
                || (decision.a != source && decision.b != source)
        })
    {
        return Err(DreamOrganizationError::MissingFact);
    }
    let protected: BTreeSet<_> = relations
        .iter()
        .filter(|r| r.origin == RelationOrigin::User)
        .map(|r| (r.source, r.target, r.kind))
        .collect();
    let mut linked = BTreeSet::from([*duplicate_groups
        .get(&source)
        .ok_or(DreamOrganizationError::MissingFact)?]);
    let mut bridges = BTreeSet::new();
    for decision in decisions
        .iter()
        .filter(|decision| decision.relation == PairRelation::DuplicateOf)
    {
        let candidate = if decision.a == source {
            decision.b
        } else {
            decision.a
        };
        let group = duplicate_groups
            .get(&candidate)
            .ok_or(DreamOrganizationError::MissingFact)?;
        if !protected_pair(
            &protected,
            NodeRef::Memory(source.0),
            NodeRef::Memory(candidate.0),
            RelationKind::DuplicateOf,
        ) && linked.insert(*group)
        {
            bridges.insert(candidate.0);
        }
    }
    let mut plan = evaluate_snapshot(decisions, memories, relations);
    plan.relation_changes.retain(|change| {
        if change.kind != RelationKind::DuplicateOf {
            return !protected_pair(&protected, change.source, change.target, change.kind);
        }
        let (NodeRef::Memory(a), NodeRef::Memory(b)) = (change.source, change.target) else {
            return false;
        };
        change.active && bridges.contains(&if a == source.0 { b } else { a })
    });
    let superseded: Vec<_> = plan
        .lifecycle_intents
        .iter()
        .filter(|intent| intent.archived)
        .map(|intent| (intent.memory_id, intent.superseded_by))
        .collect();
    let active_members = || {
        duplicate_members
            .iter()
            .filter(|member| !member.archived && !superseded.iter().any(|(id, _)| *id == member.id))
    };
    let peer = active_members().any(|member| {
        member.id != source
            && (source_fact.authority_kind == "foreign" || member.authority_kind != "foreign")
    });
    let representative = preferred_duplicate(active_members().filter(|member| {
        member.id != source || !peer || source_fact.lifecycle_state != "extracted"
    }));
    let canonical: Vec<_> = representative
        .filter(|member| {
            source_fact.authority_kind != "foreign"
                && explicit_authority_promotes(
                    &member.authority_kind,
                    &member.category,
                    &member.memory_type,
                )
        })
        .cloned()
        .into_iter()
        .collect();
    plan.lifecycle_intents = plan_lifecycle(
        source_fact,
        &superseded,
        peer,
        &canonical,
        explicit_authority_promotes(
            &source_fact.authority_kind,
            &source_fact.category,
            &source_fact.memory_type,
        ),
    );
    let mut intents = BTreeMap::new();
    for intent in plan.lifecycle_intents {
        if let Some(old) = intents.insert(intent.memory_id, intent.clone()) {
            if old != intent {
                return Err(DreamOrganizationError::ConflictingLifecycle);
            }
        }
    }
    if intents.values().any(|i| {
        i.superseded_by
            .is_some_and(|target| intents.get(&target).is_some_and(|t| t.archived))
    }) {
        return Err(DreamOrganizationError::ConflictingLifecycle);
    }
    plan.lifecycle_intents = intents.into_values().collect();
    Ok(plan)
}

fn protected_pair(
    keys: &BTreeSet<(NodeRef, NodeRef, RelationKind)>,
    a: NodeRef,
    b: NodeRef,
    kind: RelationKind,
) -> bool {
    keys.contains(&(a, b, kind)) || keys.contains(&(b, a, kind))
}
