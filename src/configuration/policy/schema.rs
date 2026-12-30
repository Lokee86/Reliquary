//! Structural schema for editors. Cross-field and route validation stays in the resolver.
use super::*;

impl RuntimePolicy {
    pub fn schema() -> Value {
        let object = |fields: Value| json!({"type":"object","additionalProperties":false,"properties":fields});
        let integer =
            |min: u64, max: u64| json!({"type":["integer","null"],"minimum":min,"maximum":max});
        let nullable = json!({"type":["string","null"]});
        let number = json!({"type":["number","null"]});
        let identifier = json!({"type":"string","pattern":"^[a-zA-Z0-9._-]{1,96}$"});
        let ops = contracts::OPERATIONS
            .iter()
            .map(|&(id, _)| id)
            .collect::<Vec<_>>();
        let reference = |name: &str| json!({"$ref":format!("#/$defs/{name}")});
        let redaction = object(json!({
            "credentials":{"type":"boolean"},"pii":{"type":"boolean"},
            "include_providers":{"type":"array","maxItems":128,"uniqueItems":true,"items":{"type":"string","pattern":"^[a-z0-9.:-]{0,252}[a-z0-9:-]$"}},
            "exclude_providers":{"type":"array","maxItems":128,"uniqueItems":true,"items":{"type":"string","pattern":"^[a-z0-9.:-]{0,252}[a-z0-9:-]$"}},
            "provider_overrides":{"type":"object","maxProperties":128,"propertyNames":{"pattern":"^[a-z0-9.:-]{0,252}[a-z0-9:-]$"},
                "additionalProperties":object(json!({"credentials":{"type":["boolean","null"]},"pii":{"type":["boolean","null"]}}))}
        }));
        let layer = json!({
            "redaction":{"anyOf":[redaction.clone(),{"type":"null"}]},
            "systems":{"type":"object","propertyNames":{"enum":SYSTEMS},
                "properties":{"entity_extraction":reference("entity_system"),"entity_resolution":reference("entity_system")},
                "additionalProperties":reference("system")},
            "operations":{"type":"object","propertyNames":{"enum":ops},"additionalProperties":reference("operation")},
            "archive":object(json!({"turns":integer(1,1024),"overlap":integer(0,1023),"passage_bytes":integer(256,12000)})),
            "retrieval":object(json!({"candidate_limit":integer(1,u64::MAX),"result_limit":integer(1,u64::MAX),"lexical_weight":number,"semantic_weight":number}))
        });
        let mut properties = layer.clone();
        properties["format_version"] = json!({"const":1});
        properties["contracts"] = json!({"type":"array","items":reference("contract")});
        let mut owner_layer = layer;
        owner_layer.as_object_mut().unwrap().remove("redaction");

        owner_layer["systems"]["additionalProperties"] = reference("owner_system");
        owner_layer["systems"]["properties"] = json!({"entity_extraction":reference("owner_entity_system"),"entity_resolution":reference("owner_entity_system")});
        properties["owners"] = json!({"type":"object","propertyNames":{"pattern":"^[0-9a-f]{32}$"},"additionalProperties":object(owner_layer)});
        properties["routes"] = json!({"type":"object","propertyNames":identifier,"additionalProperties":{"enum":contracts::SLOTS}});
        properties["limits"] = object(json!({
            "inference_in_flight":integer(1,1024),"background_in_flight":integer(1,1024),
            "wait_timeout_ms":integer(1,3600000),"max_requests":integer(1,u64::MAX),
            "models":{"type":"object","additionalProperties":{"type":"integer","minimum":1,"maximum":1024}}
        }));
        let system = object(json!({
            "redaction":{"anyOf":[redaction,{"type":"null"}]},
            "mode":{"enum":["automatic","manual","off",null]},"workers":integer(1,8),
            "pool_size":integer(1,128),"candidates_per_source":integer(1,12),
            "maintenance_interval_ms":integer(250,86400000),"max_episodes":integer(1,1024),"lease_duration_ms":integer(1000,86400000)
        }));
        let mut entity_system = system.clone();
        entity_system["properties"]["workers"] = integer(1, 16);
        let operation = object(json!({
            "route":nullable,"contract":nullable,"max_input_bytes":integer(1,16777216),"max_output_bytes":integer(1,16777216),
            "max_output_tokens":integer(1,1000000),"timeout_ms":integer(1,3600000),"temperature":{"type":["number","null"],"minimum":0,"maximum":2}
        }));
        let mut contract = object(json!({
            "id":identifier,"operation":{"enum":ops},"revision":{"type":"integer","minimum":1,"maximum":u32::MAX},
            "extends":{"type":"string"},"instructions":nullable,"instructions_append":{"type":"string"},
            "examples":{"type":"array","maxItems":32,"items":{"type":"string"}},
            "response_fields":{"type":"object","propertyNames":identifier,"additionalProperties":identifier}
        }));
        contract["required"] = json!(["operation", "id", "revision", "extends"]);
        let mut schema = object(properties);
        schema["$schema"] = json!("https://json-schema.org/draft/2020-12/schema");
        schema["title"] = json!("Reliquary runtime policy v1");
        schema["required"] = json!(["format_version"]);
        let mut owner_system = system.clone();
        owner_system["properties"]
            .as_object_mut()
            .unwrap()
            .remove("redaction");
        let mut owner_entity_system = entity_system.clone();
        owner_entity_system["properties"]
            .as_object_mut()
            .unwrap()
            .remove("redaction");
        schema["$defs"] = json!({"system":system,"entity_system":entity_system,"owner_system":owner_system,"owner_entity_system":owner_entity_system,"operation":operation,"contract":contract});
        schema
    }
}
