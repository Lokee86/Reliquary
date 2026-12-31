//! Normalize only exported summary/recap and explicit usage evidence. Never
//! turn hidden analysis text into Echo or infer absent counters.
use super::*;
use reliquary_owner_session::model::{EchoEvent, EchoEventKind};
use std::collections::BTreeMap;

const MAX_ECHO_CONTENT_BYTES: usize = 256 * 1024;

pub(super) struct Candidate {
    index: usize,
    timestamp_ns: i64,
    name: &'static str,
    kind: EchoEventKind,
    content: String,
    source_id: String,
}

pub(super) fn collect(
    message: &Message,
    index: usize,
    coverage: &mut NativeImportCoverage,
    out: &mut Vec<Candidate>,
) -> Result<(), NativeImportSourceError> {
    // A bounded single source message is decoded; only known evidence types
    // are serialized. Unknown content types and hidden analysis are not Echo.
    let raw: serde_json::Value = serde_json::from_str(message.content.get()).map_err(json_error)?;
    let typ = raw.get("content_type").and_then(|v| v.as_str());
    if message.author.role == "assistant" && matches!(typ, Some("thoughts" | "reasoning_recap")) {
        let name = if typ == Some("thoughts") {
            "chatgpt.thoughts"
        } else {
            "chatgpt.reasoning_recap"
        };
        push(
            message,
            index,
            coverage,
            out,
            name,
            EchoEventKind::ReasoningSummary,
            raw,
        )?;
    } else if message.author.role == "tool"
        || message.recipient.as_deref().is_some_and(|r| r != "all")
    {
        // No guessed call IDs, tool results, or raw private analysis.
        coverage.echo.found += 1;
        coverage.echo.unsupported += 1;
    }
    if let Some(metadata) = &message.metadata {
        // The source can expose either numeric usage object. Keep the source
        // field name and the exact counts, not inferred subtotals.
        let mut fields = serde_json::Map::new();
        for (name, value) in [
            ("usage", &metadata.usage),
            ("token_usage", &metadata.token_usage),
        ] {
            if let Some(value) = value {
                if let Some(projected) = numeric_usage(value) {
                    fields.insert(name.into(), projected);
                } else {
                    coverage.echo.found += 1;
                    coverage.echo.unsupported += 1;
                }
            }
        }
        if !fields.is_empty() {
            coverage.echo.usage_records += 1;
            push(
                message,
                index,
                coverage,
                out,
                "chatgpt.token_usage",
                EchoEventKind::Commentary,
                serde_json::Value::Object(fields),
            )?;
        }
    }
    Ok(())
}

fn numeric_usage(value: &serde_json::Value) -> Option<serde_json::Value> {
    let obj = value.as_object()?;
    let mut projected = serde_json::Map::new();
    for (key, val) in obj {
        if matches!(
            key.as_str(),
            "input_tokens"
                | "output_tokens"
                | "total_tokens"
                | "prompt_tokens"
                | "completion_tokens"
                | "cached_input_tokens"
                | "reasoning_tokens"
                | "cached_tokens"
                | "audio_tokens"
                | "accepted_prediction_tokens"
                | "rejected_prediction_tokens"
        ) && val.as_u64().is_some()
        {
            projected.insert(key.clone(), val.clone());
        } else if matches!(
            key.as_str(),
            "input_tokens_details"
                | "output_tokens_details"
                | "prompt_tokens_details"
                | "completion_tokens_details"
        ) && let Some(details) = numeric_usage(val)
        {
            projected.insert(key.clone(), details);
        }
    }
    (!projected.is_empty()).then_some(serde_json::Value::Object(projected))
}

#[allow(clippy::too_many_arguments)]
fn push(
    message: &Message,
    index: usize,
    coverage: &mut NativeImportCoverage,
    out: &mut Vec<Candidate>,
    name: &'static str,
    kind: EchoEventKind,
    payload: serde_json::Value,
) -> Result<(), NativeImportSourceError> {
    coverage.echo.found += 1;
    let Some(timestamp) = &message.create_time else {
        coverage.echo.missing_timestamp += 1;
        return Ok(());
    };
    let timestamp_ns = visible_text::timestamp_ns(timestamp.get())?;
    if timestamp_ns < 0 {
        coverage.echo.unsupported += 1;
        return Ok(());
    }
    if coverage.window.is_some_and(|w| !w.includes(timestamp_ns)) {
        coverage.echo.outside_window += 1;
        return Ok(());
    }
    let content = serde_json::to_string(&payload).map_err(json_error)?;
    if content.len() > MAX_ECHO_CONTENT_BYTES {
        coverage.echo.unsupported += 1;
        return Ok(());
    }
    out.push(Candidate {
        index,
        timestamp_ns,
        name,
        kind,
        content,
        source_id: message.id.clone(),
    });
    Ok(())
}

#[derive(Clone, Copy)]
enum Descendant {
    None,
    One(usize),
    Ambiguous,
}

impl Descendant {
    fn union(self, other: Self) -> Self {
        match (self, other) {
            (Self::None, x) | (x, Self::None) => x,
            (Self::One(a), Self::One(b)) if a == b => Self::One(a),
            _ => Self::Ambiguous,
        }
    }
}

pub(super) fn attach(
    id: &str,
    graph: &ParentGraph,
    turns: &[SourceTurn],
    retained: &[Option<usize>],
    nearest: &[Option<usize>],
    candidates: Vec<Candidate>,
    plan: &mut PlanBuilder,
) -> Result<(), NativeImportSourceError> {
    // Compute the first retained descendant frontier on *each* source
    // branch. A fork never assigns an event arbitrarily to one sibling.
    let mut descendants = vec![Descendant::None; graph.order.len()];
    for &index in graph.order.iter().rev() {
        let frontier = retained[index]
            .map(Descendant::One)
            .unwrap_or(descendants[index]);
        if let Some(parent) = graph.parents[index] {
            descendants[parent] = descendants[parent].union(frontier);
        }
    }

    let mut groups: BTreeMap<String, Vec<EchoEvent>> = BTreeMap::new();
    for candidate in candidates {
        let anchor = retained[candidate.index].or_else(|| match descendants[candidate.index] {
            Descendant::One(turn) => Some(turn),
            Descendant::None | Descendant::Ambiguous => nearest[candidate.index],
        });
        let Some(anchor) = anchor else {
            plan.coverage.echo.unattachable += 1;
            continue;
        };
        let node = &turns[anchor].id;
        let group = groups.entry(node.clone()).or_default();
        let correlation_id = format!("chatgpt:{}", candidate.source_id);
        let event = EchoEvent {
            conversation_id: id.into(),
            message_id: node.clone(),
            sequence: group.len() as u64,
            timestamp_ns: candidate.timestamp_ns,
            model_round: None,
            kind: candidate.kind,
            correlation_id: Some(correlation_id.clone()),
            name: Some(candidate.name.into()),
            content: candidate.content,
        };
        plan.action_bytes += event.content.len()
            + id.len()
            + node.len()
            + correlation_id.len()
            + candidate.name.len()
            + 64;
        if plan.action_bytes > MAX_ACTION_BYTES {
            return Err(NativeImportSourceError::Limit(
                "expanded import actions and Echo exceed the import byte budget",
            ));
        }
        group.push(event);
        plan.coverage.echo.attachable += 1;
    }
    plan.echo.extend(groups.into_values().flatten());
    Ok(())
}
