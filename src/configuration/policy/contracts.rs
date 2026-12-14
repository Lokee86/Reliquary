use super::*;

pub const OPERATIONS: &[(&str, &str)] = &[
    ("decision.entity", "entity_decision"),
    ("decision.retrieval", "retrieval_decision"),
    ("decision.chronos", "chronos_decision"),
    ("decision.contribution", "observation_contribution"),
    ("decision.verification", "observation_verification"),
    ("embedding.query", "embedding_query"),
    ("embedding.document", "embedding_document"),
    ("dream.classify", "dream_pair_classification"),
    ("dream.verify", "dream_pair_verification"),
    ("insomnia.ledger", "insomnia_authority_disposition_ledger"),
    (
        "insomnia.ledger_repair",
        "insomnia_authority_disposition_ledger_repair",
    ),
    (
        "insomnia.clause_repair",
        "insomnia_authority_disposition_clause_repair",
    ),
    ("insomnia.wording", "insomnia_memory_wording"),
    ("insomnia.ownership", "insomnia_memory_ownership"),
    ("entity.extract", "insomnia_memory_entity_mentions"),
    ("entity.resolve", "entity_resolution"),
    ("entity.admit", "entity_admission"),
    ("identity.compare", "entity_identity_comparison"),
    ("audit.discover", "memory_web_audit_v3"),
    ("perception.synthesize", "observation_synthesis_v2"),
    ("perception.receptors", "observation_receptors_v1"),
    ("ego.rel_synthesize", "reliquary_ego_rel_synthesize"),
    ("ego.rel_verify", "reliquary_ego_rel_verify"),
    ("ego.phy_draft", "ego_phy_draft"),
    ("ego.phy_compress", "ego_phy_compress"),
    ("ego.phy_verify", "ego_phy_verify"),
    ("context.investigate", "memory_context_step"),
    ("context.respond", "memory_context_response"),
];
pub(crate) fn operation(schema: &str) -> Option<&'static str> {
    OPERATIONS
        .iter()
        .find(|(_, s)| *s == schema)
        .map(|(id, _)| *id)
}
pub(super) fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub(super) const SLOTS: &[&str] = &[
    "general",
    "dream",
    "insomnia",
    "insomnia-metadata",
    "entity-extraction",
    "entity-resolution",
    "memory-context",
];
pub(super) fn slot(s: &str) -> bool {
    SLOTS.contains(&s)
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InferenceContract {
    pub operation: String,
    pub id: String,
    pub revision: u32,
    pub extends: String,
    #[serde(default)]
    pub instructions: Option<String>,
    #[serde(default)]
    pub instructions_append: String,
    #[serde(default)]
    pub examples: Vec<String>,
    #[serde(default, deserialize_with = "distinct")]
    pub response_fields: BTreeMap<String, String>,
}
pub(crate) struct BoundContract {
    pub system: String,
    pub schema: Value,
    fields: BTreeMap<String, String>,
}
const VERDICT: [&str; 3] = [
    "relation_supported",
    "direction_supported",
    "evidence_supported",
];
pub(super) fn validate_operation(
    name: &str,
    o: &OperationSettings,
    contracts: &[InferenceContract],
) -> Result<(), Error> {
    range(
        OPERATIONS.iter().any(|(id, _)| *id == name),
        "unknown operation",
    )?;
    if name.starts_with("decision.") || name.starts_with("embedding.") {
        range(
            o.route.is_none()
                && o.max_output_tokens.is_none()
                && o.temperature.is_none()
                && o.timeout_ms.is_none(),
            "use the bound decision or embedding route and byte limits",
        )?;
    }
    if name.starts_with("embedding.") {
        range(
            o.contract.is_none() && o.max_output_bytes.is_none(),
            "embedding changes require a new compatibility profile",
        )?;
    }
    range(
        o.route.as_deref().is_none_or(slot),
        "unknown completion route",
    )?;
    if let Some(id) = &o.contract {
        range(
            contracts
                .iter()
                .any(|c| c.operation == name && c.key() == *id),
            "unknown contract or wrong operation",
        )?;
    }
    range(
        [o.max_input_bytes, o.max_output_bytes]
            .into_iter()
            .flatten()
            .all(|x| (1..=16 * 1024 * 1024).contains(&x))
            && o.timeout_ms.is_none_or(|x| (1..=3600000).contains(&x))
            && o.max_output_tokens
                .is_none_or(|x| (1..=1000000).contains(&x))
            && o.temperature.is_none_or(|x| (0.0..=2.0).contains(&x)),
        "invalid operation bounds",
    )
}

pub fn builtin(name: &str) -> Result<String, Error> {
    range(
        OPERATIONS.iter().any(|(id, _)| *id == name),
        "unknown operation",
    )?;
    let version = match name {
        "dream.verify" => reliquary_dream::DREAM_VERIFIER_CONTRACT_VERSION,
        "dream.classify" => reliquary_dream::DREAM_CLASSIFIER_CONTRACT_VERSION,
        _ => "v1",
    };
    Ok(format!("builtin/{name}@{version}"))
}
impl InferenceContract {
    /// Inspect a built-in before forking it. Other operations supply their
    /// schema at execution time, including per-request candidate sets.
    pub fn describe_builtin(operation: &str) -> Result<Value, Error> {
        let id = builtin(operation)?;
        let (_, schema_name) = OPERATIONS
            .iter()
            .find(|(name, _)| *name == operation)
            .ok_or(bad("unknown operation"))?;
        let mut info = json!({"operation":operation,"id":id,"schema_name":schema_name});
        let template = match operation {
            "dream.verify" => Some((
                reliquary_dream::DREAM_VERIFIER_SYSTEM_PROMPT,
                reliquary_dream::dream_verifier_schema(),
            )),
            "dream.classify" => Some((
                reliquary_dream::DREAM_CLASSIFIER_SYSTEM_PROMPT,
                reliquary_dream::dream_classifier_schema(),
            )),
            _ => None,
        };
        if let Some((system, schema)) = template {
            info["instructions"] = json!(system);
            info["schema"] = schema;
        }
        Ok(info)
    }

    pub fn key(&self) -> String {
        format!("{}@{}", self.id, self.revision)
    }
    pub fn fork(operation: &str, id: &str, revision: u32) -> Result<Self, Error> {
        let c = Self {
            operation: operation.into(),
            id: id.into(),
            revision,
            extends: builtin(operation)?,
            instructions: None,
            instructions_append: String::new(),
            examples: vec![],
            response_fields: BTreeMap::new(),
        };
        c.validate()?;
        Ok(c)
    }
    pub fn verifier_preview(&self, answer: Option<Value>) -> Result<Value, Error> {
        range(
            self.operation == "dream.verify",
            "use a synthetic schema for this operation",
        )?;
        let mut report = self.preview(
            reliquary_dream::DREAM_VERIFIER_SYSTEM_PROMPT,
            &reliquary_dream::dream_verifier_schema(),
            answer,
        )?;
        let result = &report["response"];
        if !result.is_null() {
            let mut values = Vec::new();
            for key in VERDICT {
                values.push(match result.get(key).and_then(Value::as_str) {
                    Some(value @ ("yes" | "no" | "uncertain")) => value,
                    _ => return Err(bad("invalid verification signal")),
                });
            }
            range(
                result.as_object().is_some_and(|m| m.len() == 3),
                "unexpected verifier fields",
            )?;
            report["verdict"] = json!(if values.contains(&"no") {
                "reject"
            } else if values.contains(&"uncertain") {
                "uncertain"
            } else {
                "accept"
            });
        }
        Ok(report)
    }
    pub fn validate(&self) -> Result<(), Error> {
        range(
            !self.operation.starts_with("embedding."),
            "embedding changes require a new compatibility profile",
        )?;
        range(
            !self.operation.starts_with("decision.") || self.response_fields.is_empty(),
            "decision choices and response fields are fixed",
        )?;
        range(
            identifier(&self.id) && self.revision > 0 && self.extends == builtin(&self.operation)?,
            "invalid contract ID, revision or base",
        )?;
        range(
            self.instructions
                .as_ref()
                .is_none_or(|s| !s.trim().is_empty() && s.len() <= 65536)
                && self.instructions_append.len() <= 65536
                && self.examples.len() <= 32
                && self.examples.iter().all(|v| v.len() <= 8192),
            "invalid instructions or examples",
        )?;
        if !self.response_fields.is_empty() {
            let outputs = self.response_fields.values().collect::<BTreeSet<_>>();
            range(
                outputs.len() == self.response_fields.len()
                    && self.response_fields.len() <= 128
                    && self
                        .response_fields
                        .iter()
                        .all(|(k, v)| identifier(k) && identifier(v)),
                "ambiguous response field mapping",
            )?;
            if self.operation == "dream.classify" {
                self.bind("", &reliquary_dream::dream_classifier_schema())?;
            }
            if self.operation == "dream.verify" {
                range(
                    self.response_fields.len() == 3
                        && VERDICT
                            .iter()
                            .all(|k| self.response_fields.contains_key(*k)),
                    "verifier must preserve three independent fields",
                )?;
            }
        }
        Ok(())
    }
    pub(crate) fn bind(&self, system: &str, schema: &Value) -> Result<BoundContract, Error> {
        let mut prompt = self.instructions.as_deref().unwrap_or(system).to_owned();
        for extra in std::iter::once(&self.instructions_append).chain(&self.examples) {
            if !extra.is_empty() {
                prompt.push('\n');
                prompt.push_str(extra);
            }
        }
        let mut schema = schema.clone();
        if !self.response_fields.is_empty() {
            let fields = &self.response_fields;
            let props = schema
                .get_mut("properties")
                .and_then(Value::as_object_mut)
                .ok_or(bad("mapping requires object schema"))?;
            range(
                props.len() == fields.len() && props.keys().all(|k| fields.contains_key(k)),
                "response mapping must cover exactly the schema",
            )?;
            for (k, v) in std::mem::take(props) {
                props.insert(fields[&k].clone(), v);
            }
            if let Some(keys) = schema.get_mut("required").and_then(Value::as_array_mut) {
                for name in keys {
                    *name = json!(
                        fields
                            .get(name.as_str().unwrap_or(""))
                            .ok_or(bad("unknown required field"))?
                    );
                }
            }
        }
        Ok(BoundContract {
            system: prompt,
            schema,
            fields: self.response_fields.clone(),
        })
    }
    /// Render a synthetic contract and validate an optional mapped reply without a provider.
    pub fn preview(
        &self,
        system: &str,
        schema: &Value,
        answer: Option<Value>,
    ) -> Result<Value, Error> {
        self.validate()?;
        let bound = self.bind(system, schema)?;
        let answer = answer.map(|a| bound.decode(a)).transpose()?;
        Ok(
            json!({"instructions":bound.system,"schema":bound.schema,"response":answer,"digest":fingerprint(self)}),
        )
    }
}
impl BoundContract {
    pub fn decode(&self, mut answer: Value) -> Result<Value, Error> {
        if !self.fields.is_empty() {
            let received = answer.as_object_mut().ok_or(bad("expected object reply"))?;
            let mut mapped = serde_json::Map::new();
            for (field, name) in &self.fields {
                if let Some(value) = received.remove(name) {
                    mapped.insert(field.clone(), value);
                } else if self.schema["required"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == name))
                {
                    return Err(bad("missing required response field"));
                }
            }
            range(received.is_empty(), "unknown response field")?;
            answer = Value::Object(mapped);
        }
        Ok(answer)
    }
}
