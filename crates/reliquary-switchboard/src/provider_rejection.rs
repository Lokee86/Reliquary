//! Content-free, bounded HTTP refusal metadata. Provider bodies and arbitrary
//! error strings must never escape this transport boundary.
use serde::{Serialize, Serializer};
use serde_json::Value;
use std::io::Read;

const MAX_ERROR_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderRejectionCategory {
    Unclassified,
    BodyUnavailable,
    BodyTooLarge,
    ModerationOrContentPolicy,
    GuardrailBlock,
    BudgetBlock,
    RegionalRestriction,
    PermissionDenied,
    ProviderRefusal,
}

impl ProviderRejectionCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unclassified => "unclassified",
            Self::BodyUnavailable => "body_unavailable",
            Self::BodyTooLarge => "body_too_large",
            Self::ModerationOrContentPolicy => "moderation_or_content_policy",
            Self::GuardrailBlock => "guardrail_block",
            Self::BudgetBlock => "budget_block",
            Self::RegionalRestriction => "regional_restriction",
            Self::PermissionDenied => "permission_denied",
            Self::ProviderRefusal => "provider_refusal",
        }
    }
}

/// Hash a syntactically recognized provider request identifier. Never expose
/// its original characters, which may be controlled by an untrusted endpoint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProviderRequestCorrelation([u8; 16]);

impl ProviderRequestCorrelation {
    pub fn hex(self) -> String {
        hex::encode(self.0)
    }
}

impl Serialize for ProviderRequestCorrelation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(self.0))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct ProviderRejection {
    pub status: u16,
    pub category: ProviderRejectionCategory,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_correlation: Option<ProviderRequestCorrelation>,
}

impl ProviderRejection {
    pub(crate) fn from_response(response: reqwest::blocking::Response, read_body: bool) -> Self {
        let status = response.status().as_u16();
        let request_correlation = correlation(response.headers());
        let category = if !read_body {
            // Never turn an unbounded generation transport's immediate refusal
            // into an unbounded body read just to obtain optional diagnostics.
            ProviderRejectionCategory::BodyUnavailable
        } else if response
            .content_length()
            .is_some_and(|len| len > MAX_ERROR_BYTES as u64)
        {
            ProviderRejectionCategory::BodyTooLarge
        } else {
            let mut bytes = Vec::new();
            if response
                .take((MAX_ERROR_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .is_ok()
            {
                category(&bytes)
            } else {
                ProviderRejectionCategory::BodyUnavailable
            }
        };
        Self {
            status,
            category,
            request_correlation,
        }
    }
}

fn category(bytes: &[u8]) -> ProviderRejectionCategory {
    use ProviderRejectionCategory::*;
    if bytes.len() > MAX_ERROR_BYTES {
        return BodyTooLarge;
    }
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Unclassified;
    };
    // Inspect exact allowlisted fields only. Do not infer policy refusal from
    // arbitrary text, a status alone, or unrestricted provider metadata.
    [
        "/error_type",
        "/error/error_type",
        "/error/type",
        "/error/code",
        "/error/metadata/error_type",
        "/error/metadata/code",
        "/error/metadata/provider_code",
    ]
    .iter()
    .filter_map(|field| value.pointer(field).and_then(Value::as_str))
    .find_map(|code| match code {
        "content_policy_violation" | "moderation_blocked" | "moderation_flagged" => {
            Some(ModerationOrContentPolicy)
        }
        "guardrail_blocked" | "guardrail_violation" => Some(GuardrailBlock),
        "budget_limit_exceeded" | "budget_exceeded" => Some(BudgetBlock),
        "regional_restriction" | "region_not_supported" => Some(RegionalRestriction),
        "permission_denied" | "insufficient_permissions" => Some(PermissionDenied),
        "refusal" => Some(ProviderRefusal),
        _ => None,
    })
    .unwrap_or(Unclassified)
}

fn correlation(headers: &reqwest::header::HeaderMap) -> Option<ProviderRequestCorrelation> {
    let id = ["x-openrouter-request-id", "x-request-id"]
        .into_iter()
        .filter_map(|name| headers.get(name).and_then(|value| value.to_str().ok()))
        .find(|id| {
            let prefixed = ["req_", "req-", "gen-emb-", "gen-"].iter().any(|prefix| {
                id.strip_prefix(prefix).is_some_and(|tail| {
                    tail.len() >= 8
                        && tail
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                })
            });
            let uuid = id.len() == 36
                && id.bytes().enumerate().all(|(i, c)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        c == b'-'
                    } else {
                        c.is_ascii_hexdigit()
                    }
                });
            id.len() <= 96 && (prefixed || uuid)
        })?;
    let hash = ring::digest::digest(&ring::digest::SHA256, id.as_bytes());
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&hash.as_ref()[..16]);
    Some(ProviderRequestCorrelation(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_categories_and_hashed_ids_exclude_provider_text() {
        assert_eq!(
            category(br#"{"error":{"code":"guardrail_blocked","message":"private sentinel"}}"#),
            ProviderRejectionCategory::GuardrailBlock
        );
        assert_eq!(
            category(br#"{"error":{"code":"private sentinel","message":"permission_denied"}}"#),
            ProviderRejectionCategory::Unclassified
        );
        assert_eq!(
            category(&vec![b'a'; MAX_ERROR_BYTES + 1]),
            ProviderRejectionCategory::BodyTooLarge
        );
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("x-request-id", "private sentinel".parse().unwrap());
        assert!(correlation(&headers).is_none());
        headers.insert("x-request-id", "req_PRIVATE_SENTINEL".parse().unwrap());
        let reference = correlation(&headers).unwrap();
        let serialized = serde_json::to_string(&reference).unwrap();
        assert!(!serialized.contains("PRIVATE"));
        assert_eq!(serialized.len(), 34);
        assert_eq!(correlation(&headers), Some(reference));
    }
}
