//! Privacy transformation at the model boundary. Original inputs and evidence never change.
use crate::RedactionSettings;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

pub(super) struct Redaction {
    settings: Option<RedactionSettings>,
    replacements: Vec<(Zeroizing<String>, String)>,
}
type Error = &'static str;
impl Redaction {
    pub fn new(settings: Option<&RedactionSettings>, host: Option<&str>) -> Self {
        Self {
            settings: settings.and_then(|p| p.effective(host)),
            replacements: vec![],
        }
    }
    pub fn active(&self) -> bool {
        self.settings.is_some()
    }
    fn token(&mut self, value: &str, source: &str) -> Result<String, Error> {
        if let Some((_, alias)) = self
            .replacements
            .iter()
            .find(|(raw, _)| raw.as_str() == value)
        {
            return Ok(alias.clone());
        }
        // Preserve UTF-8 byte length so span coordinates still refer to the original source.
        // A request-local random alias is not a stable fingerprint of the private value.
        // Very short secrets cannot be reliably substituted and restored without
        // confusing unrelated model output. Fail closed, never send them verbatim.
        if value.is_empty() {
            return Ok(String::new());
        }
        if value.len() < 4 {
            return Err("sensitive span too short for reversible redaction");
        }
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        let mut random = vec![0u8; value.len()];
        for _ in 0..128 {
            getrandom::fill(&mut random).map_err(|_| "redaction entropy unavailable")?;
            let mut alias: String = random
                .iter()
                .map(|b| alphabet[*b as usize % alphabet.len()] as char)
                .collect();
            alias.replace_range(..1, "~");
            alias.replace_range(alias.len() - 1.., "~");
            if alias != value
                && !source.contains(&alias)
                && self.replacements.iter().all(|(raw, other)| {
                    !raw.contains(&alias) && !other.contains(&alias) && !alias.contains(other)
                })
            {
                self.replacements
                    .push((Zeroizing::new(value.to_owned()), alias.clone()));
                return Ok(alias);
            }
        }
        Err("could not generate a distinct redaction alias")
    }
    pub fn prime_text(&mut self, source: &str) -> Result<(), Error> {
        let Some(settings) = &self.settings else {
            return Ok(());
        };
        let spans = reliquary_archive::sensitive_spans(
            source,
            0..source.len(),
            settings.credentials,
            settings.pii,
        );
        for (span, _) in spans {
            self.token(&source[span], source)?;
        }
        Ok(())
    }
    pub fn prime(&mut self, value: &Value) -> Result<(), Error> {
        match value {
            Value::String(s) => self.prime_text(s)?,
            Value::Array(items) => {
                for v in items {
                    self.prime(v)?;
                }
            }
            Value::Object(fields) => {
                for (key, v) in fields {
                    self.prime_text(key)?;
                    if let (Some(settings), Some(text)) = (&self.settings, v.as_str()) {
                        // Reconstruct field context for a value that has no standalone match,
                        // such as a password or government ID in a typed JSON object.
                        let alone = reliquary_archive::sensitive_spans(
                            text,
                            0..text.len(),
                            settings.credentials,
                            settings.pii,
                        );
                        if alone.is_empty() {
                            let context = format!("{key}: \"{text}\"");
                            let start = key.len() + 3;
                            if reliquary_archive::sensitive_spans(
                                &context,
                                0..context.len(),
                                settings.credentials,
                                settings.pii,
                            )
                            .iter()
                            .any(|(span, _)| span.start >= start && span.end > start)
                            {
                                self.token(text, &context)?;
                            }
                        }
                    }
                    if let (Some(settings), Some(number)) = (&self.settings, v.as_number()) {
                        let context = format!("{key}: {number}");
                        let start = key.len() + 2;
                        if reliquary_archive::sensitive_spans(
                            &context,
                            0..context.len(),
                            settings.credentials,
                            settings.pii,
                        )
                        .iter()
                        .any(|(span, _)| span.start >= start && span.end > start)
                            && matches!(
                                key.to_ascii_lowercase().as_str(),
                                "phone"
                                    | "mobile"
                                    | "telephone"
                                    | "fax"
                                    | "ssn"
                                    | "sin"
                                    | "passport"
                                    | "id_number"
                                    | "credit_card"
                                    | "bank_account"
                                    | "password"
                                    | "pin"
                                    | "token"
                                    | "secret"
                                    | "api_key"
                            )
                        {
                            return Err(
                                "sensitive numeric field requires a textual source contract",
                            );
                        }
                    }
                    self.prime(v)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn prime_payload(&mut self, input: &str) -> Result<(), Error> {
        match serde_json::from_str::<Value>(input) {
            Ok(v) => self.prime(&v),
            Err(_) => self.prime_text(input),
        }
    }
    pub fn text(&mut self, source: &str) -> Result<String, Error> {
        let Some(settings) = &self.settings else {
            return Ok(source.to_owned());
        };
        let mut spans = reliquary_archive::sensitive_spans(
            source,
            0..source.len(),
            settings.credentials,
            settings.pii,
        )
        .into_iter()
        .map(|(span, _)| span)
        .collect::<Vec<_>>();
        for (raw, _) in &self.replacements {
            spans.extend(
                source
                    .match_indices(raw.as_str())
                    .map(|(at, value)| at..at + value.len()),
            );
        }
        spans.sort_by_key(|span| (span.start, std::cmp::Reverse(span.end)));
        let mut merged: Vec<std::ops::Range<usize>> = vec![];
        for span in spans {
            if let Some(last) = merged.last_mut()
                && span.start < last.end
            {
                last.end = last.end.max(span.end);
            } else {
                merged.push(span);
            }
        }
        let mut result = String::with_capacity(source.len());
        let mut cursor = 0;
        for span in merged {
            result.push_str(&source[cursor..span.start]);
            result.push_str(&self.token(&source[span.clone()], source)?);
            cursor = span.end;
        }
        result.push_str(&source[cursor..]);
        Ok(result)
    }
    pub fn value(&mut self, value: &Value) -> Result<Value, Error> {
        if !self.active() {
            return Ok(value.clone());
        }
        self.prime(value)?;
        self.transform(value)
    }
    fn transform(&mut self, value: &Value) -> Result<Value, Error> {
        match value {
            Value::String(s) => Ok(Value::String(self.text(s)?)),
            Value::Array(items) => items
                .iter()
                .map(|v| self.transform(v))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            Value::Object(fields) => {
                let mut out = Map::new();
                for (key, value) in fields {
                    let key = self.text(key)?;
                    if out.insert(key, self.transform(value)?).is_some() {
                        return Err("redaction produced duplicate JSON keys");
                    }
                }
                // Known exact-span contracts require the quoted mention to remain consistent
                // with the transformed title/content, including a partially covered span.
                if let Some(mention) = out.get("mention").and_then(Value::as_object) {
                    let field = mention.get("field").and_then(Value::as_str);
                    let start = mention.get("start_byte").and_then(Value::as_u64);
                    let end = mention.get("end_byte").and_then(Value::as_u64);
                    if let (Some(field), Some(start), Some(end)) = (field, start, end)
                        && let Some(source) = out.get(field).and_then(Value::as_str)
                        && let Some(surface) = source.get(start as usize..end as usize)
                    {
                        let surface = surface.to_owned();
                        if let Some(Value::Object(mention)) = out.get_mut("mention") {
                            mention.insert("text".to_owned(), Value::String(surface));
                        }
                    }
                }
                Ok(Value::Object(out))
            }
            _ => Ok(value.clone()),
        }
    }
    /// Decode JSON before redacting, so escapes cannot hide private values from detectors.
    pub fn payload(&mut self, input: &str) -> Result<String, Error> {
        if !self.active() {
            return Ok(input.to_owned());
        }
        match serde_json::from_str::<Value>(input) {
            Ok(value) => serde_json::to_string(&self.value(&value)?)
                .map_err(|_| "redacted payload serialization failed"),
            Err(_) => self.text(input),
        }
    }
    pub fn restore_text(&self, text: &str) -> String {
        let mut result = String::with_capacity(text.len());
        let mut cursor = 0;
        while cursor < text.len() {
            let next = self
                .replacements
                .iter()
                .filter_map(|(raw, alias)| {
                    text[cursor..]
                        .find(alias)
                        .map(|at| (cursor + at, alias.len(), raw.as_str()))
                })
                .min_by_key(|(at, len, _)| (*at, std::cmp::Reverse(*len)));
            let Some((at, len, raw)) = next else {
                break;
            };
            result.push_str(&text[cursor..at]);
            result.push_str(raw);
            cursor = at + len;
        }
        result.push_str(&text[cursor..]);
        result
    }
    pub fn restore(&self, value: Value) -> Result<Value, Error> {
        match value {
            Value::String(s) => Ok(Value::String(self.restore_text(&s))),
            Value::Array(items) => items
                .into_iter()
                .map(|v| self.restore(v))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array),
            Value::Object(fields) => {
                let mut out = Map::new();
                for (key, value) in fields {
                    if out
                        .insert(self.restore_text(&key), self.restore(value)?)
                        .is_some()
                    {
                        return Err("redaction restoration produced duplicate JSON keys");
                    }
                }
                Ok(Value::Object(out))
            }
            _ => Ok(value),
        }
    }
}

/// Embedding input uses deterministic markers rather than request-local aliases.
/// Known private values are consistently masked across this entire request,
/// including repetitions outside their originally labelled context.
#[cfg(test)]
pub(super) fn embedding_text(settings: &RedactionSettings, input: &str) -> String {
    embedding_texts(settings, &[input.to_owned()]).remove(0)
}
pub(super) fn embedding_texts(settings: &RedactionSettings, inputs: &[String]) -> Vec<String> {
    let detections = inputs
        .iter()
        .map(|input| {
            reliquary_archive::sensitive_spans(
                input,
                0..input.len(),
                settings.credentials,
                settings.pii,
            )
        })
        .collect::<Vec<_>>();
    let known = inputs
        .iter()
        .zip(&detections)
        .flat_map(|(input, spans)| {
            spans
                .iter()
                .filter(|(span, _)| !span.is_empty())
                .map(|(span, label)| (&input[span.clone()], *label))
        })
        .collect::<Vec<_>>();
    inputs
        .iter()
        .zip(detections)
        .map(|(input, mut spans)| {
            for (raw, label) in &known {
                spans.extend(
                    input
                        .match_indices(*raw)
                        .map(|(start, value)| (start..start + value.len(), *label)),
                );
            }
            spans.sort_by_key(|(span, label)| (span.start, std::cmp::Reverse(span.end), *label));
            let mut out = String::with_capacity(input.len());
            let mut cursor = 0;
            for (span, label) in spans {
                if span.is_empty() || span.end <= cursor {
                    continue;
                }
                if span.start >= cursor {
                    out.push_str(&input[cursor..span.start]);
                    out.push_str(label);
                }
                cursor = span.end;
            }
            out.push_str(&input[cursor..]);
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn nested_candidates_are_private_and_original_span_round_trips() {
        let policy = RedactionSettings {
            pii: true,
            ..Default::default()
        };
        let mut privacy = Redaction::new(Some(&policy), Some("api.example.test"));
        let email = "user@example.test";
        let input = json!({"title": "Contact", "content": format!("Reach {email}"),
            "mention":{"field":"content","start_byte":6,"end_byte":6+email.len(),"text":email},
            "candidates":[{"name":email,"aliases":[email],"summary":format!("Address {email}")}]});
        let redacted = privacy.value(&input).unwrap();
        assert!(!redacted.to_string().contains(email));
        assert_eq!(
            redacted["content"].as_str().unwrap().len(),
            input["content"].as_str().unwrap().len()
        );
        assert_eq!(
            redacted["mention"]["text"],
            redacted["candidates"][0]["name"]
        );
        assert_eq!(privacy.restore(redacted).unwrap(), input);
    }
    #[test]
    fn configuration_and_deterministic_embedding_filters() {
        let policy = RedactionSettings {
            credentials: true,
            include_providers: vec!["api.example.test".into()],
            exclude_providers: vec!["local.test".into()],
            ..Default::default()
        };
        assert!(Redaction::new(Some(&policy), Some("api.example.test")).active());
        assert!(!Redaction::new(Some(&policy), Some("local.test")).active());
        assert!(Redaction::new(Some(&policy), None).active());
        assert!(Redaction::new(Some(&policy), Some("openrouter.ai")).active());
        assert_eq!(
            embedding_text(&policy, "Contact user@example.test"),
            "Contact user@example.test"
        );
        assert_eq!(
            embedding_text(&policy, "password=fictional-value"),
            "password=[SECRET]"
        );
    }
}

#[cfg(test)]
mod privacy_boundary_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn labelled_credential_is_redacted_even_when_repeated_unlabelled() {
        let policy = RedactionSettings {
            credentials: true,
            ..Default::default()
        };
        let mut p = Redaction::new(Some(&policy), Some("api.example.test"));
        let payload = json!({"a":"fictional-secret-value","z":"password=fictional-secret-value"});
        let redacted = p.value(&payload).unwrap();
        assert!(!redacted.to_string().contains("fictional-secret-value"));
        assert_eq!(p.restore(redacted).unwrap(), payload);
        let typed = json!({"password":"another-fictional-value"});
        let sanitized = p.value(&typed).unwrap();
        assert!(!sanitized.to_string().contains("another-fictional-value"));
        assert_eq!(p.restore(sanitized).unwrap(), typed);
        assert!(p.text("password=x").is_err());
    }
}

#[cfg(test)]
mod unicode_span_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn redaction_keeps_original_utf8_byte_coordinates_and_repeated_value_equality() {
        let policy = RedactionSettings {
            pii: true,
            ..Default::default()
        };
        let mut redactor = Redaction::new(Some(&policy), Some("api.example.test"));
        let email = "tést@exämple.test";
        let prefix = "☎ café ";
        let content = format!("{prefix}{email} afterwards");
        let value = json!({"content":content,"mention":{"field":"content","start_byte":prefix.len(),"end_byte":prefix.len()+email.len(),"text":email},"candidates":[{"name":email}]});
        let sanitized = redactor.value(&value).unwrap();
        let text = sanitized["content"].as_str().unwrap();
        assert_eq!(text.len(), content.len());
        assert!(!text.contains(email));
        assert_eq!(
            &text[prefix.len()..prefix.len() + email.len()],
            sanitized["candidates"][0]["name"].as_str().unwrap()
        );
        assert_eq!(redactor.restore(sanitized).unwrap(), value);
    }
}

#[cfg(test)]
mod regression_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn redaction_empty_quoted_assignment_is_not_a_secret() {
        let policy = RedactionSettings {
            credentials: true,
            ..Default::default()
        };
        let mut redactor = Redaction::new(Some(&policy), Some("api.example.test"));
        let sample = json!({"turns":[{"content":"sample: password=\"\" and token=''" }]});
        assert_eq!(redactor.value(&sample).unwrap(), sample);
        assert_eq!(redactor.replacements.len(), 0);
        assert!(redactor.text("password=x").is_err());
    }
    #[test]
    fn redaction_documented_example_is_parseable_and_overrides_the_global_policy() {
        let guide = include_str!("../../docs/configured-runtime.md");
        let section = guide
            .split("### Outbound inference redaction")
            .nth(1)
            .unwrap();
        let sample = section
            .split("```json")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        let policy = crate::RuntimePolicy::parse(sample.as_bytes()).unwrap();
        let resolved = policy
            .effective(None, crate::RetrievalConfig::default())
            .unwrap();
        assert_eq!(resolved["systems"]["vectors"]["redaction"]["pii"], false);
        assert_eq!(resolved["systems"]["dream"]["redaction"]["pii"], true);
        assert_eq!(resolved["systems"]["vectors"]["redaction_origin"], "system");
    }
}
