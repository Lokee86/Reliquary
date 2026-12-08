use crate::{invalid, local_host::now_ns, parse_hex};
use reliquary_memory::{
    ContextSourceReference, CreateMemoryRequest, EgoPinId, EgoPinPatch, EgoPinPriority,
    MAX_MANAGEMENT_PAGE_ITEMS, MemoryContextFollowUp, ProductError, StandaloneOperation,
    StandalonePinAdjustment, StandaloneScope,
};
use rmcp::model::{CallToolRequestParams, Tool};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::Arc,
};

const MAX_PACKAGES: usize = 50;

pub(super) struct Packages(VecDeque<(String, Vec<ContextSourceReference>)>);

impl Default for Packages {
    fn default() -> Self {
        Self(VecDeque::with_capacity(MAX_PACKAGES))
    }
}

impl Packages {
    pub(super) fn retain(&mut self, result: &Value) {
        let Some(package) = result["package_id"].as_str() else {
            return;
        };
        let Some(evidence) = result["evidence"].as_object() else {
            return;
        };
        let Ok(evidence) = evidence
            .values()
            .cloned()
            .map(serde_json::from_value)
            .collect()
        else {
            return;
        };
        if self.0.len() == MAX_PACKAGES {
            self.0.pop_front();
        }
        self.0.push_back((package.to_owned(), evidence));
    }

    fn previous(&self, ids: &[String]) -> (Vec<ContextSourceReference>, usize) {
        let mut references = Vec::new();
        let mut unavailable = 0;
        let mut seen = BTreeSet::new();
        for requested in ids {
            if !seen.insert(requested.as_str()) {
                continue;
            }
            let Some((_, sources)) = self.0.iter().find(|(id, _)| id == requested) else {
                unavailable += 1;
                continue;
            };
            let remaining = MAX_MANAGEMENT_PAGE_ITEMS - references.len();
            if sources.len() > remaining {
                unavailable += 1;
            }
            references.extend(sources.iter().take(remaining).cloned());
        }
        (references, unavailable)
    }
}

#[derive(Deserialize)]
#[serde(tag = "tool", content = "arguments", rename_all = "snake_case")]
enum Call {
    MemoryContextRetrieval(Context),
    ArchiveRead(Exact),
    EchoRead(Exact),
    MemoryRead(Exact),
    MemoryTraverse(Exact),
    CreateMemory(Save),
    LookupAnchors(Lookup),
    PinAnchor(Pin),
    ModifyAnchor(Edit),
    DeleteAnchor(Delete),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Context {
    question: String,
    #[serde(default)]
    earlier_packages: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Exact {
    reference: ContextSourceReference,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Save {
    scope: StandaloneScope,
    request_id: String,
    title: String,
    content: String,
    category: String,
    #[serde(rename = "type")]
    memory_type: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    scope: StandaloneScope,
    query: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Priority {
    #[serde(alias = "Low")]
    Low,
    #[serde(alias = "Normal")]
    Normal,
    #[serde(alias = "High")]
    High,
}

impl From<Priority> for EgoPinPriority {
    fn from(priority: Priority) -> Self {
        match priority {
            Priority::Low => Self::Low,
            Priority::Normal => Self::Normal,
            Priority::High => Self::High,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    scope: StandaloneScope,
    text: String,
    priority: Option<Priority>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    scope: StandaloneScope,
    id: String,
    revision: u64,
    text: Option<String>,
    priority: Option<Priority>,
    adjust_priority: Option<StandalonePinAdjustment>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delete {
    scope: StandaloneScope,
    id: String,
    revision: u64,
}

pub(super) fn operation(
    request: CallToolRequestParams,
    packages: &Packages,
) -> Result<StandaloneOperation, ProductError> {
    let call: Call = serde_json::from_value(json!({
        "tool": request.name,
        "arguments": request.arguments.unwrap_or_default(),
    }))
    .map_err(|error| {
        invalid(format!(
            "Unknown tool or invalid tool arguments ({error}). Use the tools/list schema."
        ))
    })?;
    Ok(match call {
        Call::MemoryContextRetrieval(Context {
            question,
            earlier_packages,
        }) => {
            if earlier_packages.len() > MAX_PACKAGES {
                return Err(invalid("Too many earlier Context packages"));
            }
            let (earlier, unavailable_packages) = packages.previous(&earlier_packages);
            StandaloneOperation::Context {
                question,
                earlier,
                unavailable_packages,
                request_time_ns: now_ns()?,
                calendar_zone: default_calendar_zone(),
            }
        }
        Call::ArchiveRead(Exact { reference }) => StandaloneOperation::Exact {
            kind: MemoryContextFollowUp::Archive,
            reference,
        },
        Call::EchoRead(Exact { reference }) => StandaloneOperation::Exact {
            kind: MemoryContextFollowUp::Echo,
            reference,
        },
        Call::MemoryRead(Exact { reference }) => StandaloneOperation::Exact {
            kind: MemoryContextFollowUp::Memory,
            reference,
        },
        Call::MemoryTraverse(Exact { reference }) => StandaloneOperation::Exact {
            kind: MemoryContextFollowUp::Traverse,
            reference,
        },
        Call::CreateMemory(Save {
            scope,
            request_id,
            title,
            content,
            category,
            memory_type,
        }) => StandaloneOperation::Save {
            scope,
            request: CreateMemoryRequest {
                request_id,
                title,
                content,
                category,
                memory_type,
                created_at_ns: now_ns()?,
            },
        },
        Call::LookupAnchors(Lookup { scope, query }) => StandaloneOperation::Pins { scope, query },
        Call::PinAnchor(Pin {
            scope,
            text,
            priority,
        }) => StandaloneOperation::Pin {
            scope,
            text,
            priority: priority.map(Into::into),
        },
        Call::ModifyAnchor(Edit {
            scope,
            id,
            revision,
            text,
            priority,
            adjust_priority,
        }) => StandaloneOperation::EditPin {
            scope,
            id: EgoPinId(parse_hex(&id, "Pin ID")?),
            revision,
            patch: EgoPinPatch {
                text,
                priority: priority.map(Into::into),
            },
            adjust: adjust_priority,
        },
        Call::DeleteAnchor(Delete {
            scope,
            id,
            revision,
        }) => StandaloneOperation::DeletePin {
            scope,
            id: EgoPinId(parse_hex(&id, "Pin ID")?),
            revision,
        },
    })
}

pub(super) fn definitions(read_only: bool) -> Vec<Tool> {
    let text = json!({"type":"string","minLength":1});
    let scope = json!({"type":"string","enum":["rel","phy"]});
    let priority = json!({"type":"string","enum":["low","normal","high"]});
    let id = json!({"type":"string","pattern":"^[0-9a-fA-F]{32}$"});
    let revision = json!({"type":"integer","minimum":1});
    let exact = |name, description| {
        tool(
            name,
            description,
            json!({"reference": source_schema()}),
            &["reference"],
        )
    };
    let mut tools = vec![
        tool(
            "memory_context_retrieval",
            "Ask Reliquary about earlier work. Returns sourced claims, evidence references and gaps.",
            json!({"question": {"type":"string","minLength":1,"maxLength":4096},
                "earlier_packages":{"type":"array","items":{"type":"string"},"maxItems":MAX_PACKAGES}}),
            &["question"],
        ),
        exact(
            "archive_read",
            "Read an exact Archive conversation range from a known source locator.",
        ),
        exact(
            "echo_read",
            "Read execution evidence attached to a known Archive source range.",
        ),
        exact(
            "memory_read",
            "Read a known exact Memory or Observation reference.",
        ),
        exact(
            "memory_traverse",
            "Explore eligible graph neighbors from a known exact Memory.",
        ),
        tool(
            "lookup_anchors",
            "Find saved Pins in the selected REL or PHY.",
            json!({"scope":scope,"query":{"type":"string","maxLength":2500}}),
            &["scope"],
        ),
    ];
    if !read_only {
        tools.extend([
            tool(
                "create_memory",
                "Save explicit text when the user asks you to remember it. Reuse the request ID on retry.",
                json!({"scope":scope,"request_id":{"type":"string","minLength":1,"maxLength":256},
                    "title":text,"content":text,"category":text,"type":text}),
                &[
                    "scope",
                    "request_id",
                    "title",
                    "content",
                    "category",
                    "type",
                ],
            ),
            tool(
                "pin_anchor",
                "Save a standing instruction when the user asks to pin it.",
                json!({"scope":scope,"text":text,"priority":priority}),
                &["scope", "text"],
            ),
            tool(
                "modify_anchor",
                "Edit a current Pin. For a clear reaffirmation or softening, use a priority-only adjustment.",
                json!({"scope":scope,"id":id,"revision":revision,"text":text,"priority":priority,
                    "adjust_priority":{"type":"string","enum":["reaffirm","soften"]}}),
                &["scope", "id", "revision"],
            ),
            tool(
                "delete_anchor",
                "Remove the specified current Pin when the user asks.",
                json!({"scope":scope,"id":id,"revision":revision}),
                &["scope", "id", "revision"],
            ),
        ]);
    }
    tools
}

fn tool(
    name: &'static str,
    description: &'static str,
    properties: Value,
    required: &[&str],
) -> Tool {
    let schema = json!({
        "type": "object", "properties": properties, "required": required, "additionalProperties": false,
    });
    Tool::new(
        name,
        description,
        Arc::new(schema.as_object().expect("tool input is an object").clone()),
    )
}

fn source_schema() -> Value {
    let owner = json!({"type":"string","pattern":"^[0-9a-fA-F]{32}$"});
    let hash = json!({"type":"string","pattern":"^[0-9a-fA-F]{64}$"});
    let bytes32 = json!({"type":"array","minItems":32,"maxItems":32,
        "items":{"type":"integer","minimum":0,"maximum":255}});
    let coordinate = json!({"type":"string","minLength":1});
    let number = json!({"type":"integer","minimum":0});
    json!({"oneOf":[
        {"type":"object","additionalProperties":false,"required":["kind","owner_id","memory_id","revision"],
            "properties":{"kind":{"const":"memory"},"owner_id":owner,"memory_id":hash,
                "revision":{"type":"integer","minimum":1},"body_id":hash,"generation":bytes32}},
        {"type":"object","additionalProperties":false,"required":["kind","citation"],
            "properties":{"kind":{"const":"observation"},
                "citation":{"type":"object","description":"Exact Observation citation from Context or inspection"}}},
        {"type":"object","additionalProperties":false,"required":["kind","owner_id","conversation","start_node","end_node"],
            "properties":{"kind":{"const":"archive"},"owner_id":owner,"conversation":coordinate,
                "start_node":coordinate,"end_node":coordinate,"generation":bytes32,"archive_version":number,
                "start_byte":number,"end_byte":number}},
    ]})
}

fn default_calendar_zone() -> String {
    if let Ok(tz) = std::env::var("TZ") {
        let trimmed = tz.trim().trim_start_matches(':');
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    #[cfg(unix)]
    {
        if let Ok(target) = std::fs::read_link("/etc/localtime")
            && let Some(text) = target.to_str()
            && let Some((_, zone)) = text.rsplit_once("/zoneinfo/")
            && !zone.is_empty()
        {
            return zone.to_owned();
        }
        if let Ok(contents) = std::fs::read_to_string("/etc/timezone") {
            let trimmed = contents.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    "UTC".to_owned()
}
