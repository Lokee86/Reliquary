use crate::compatibility_vector::{cosine, validate_vectors};
use crate::{
    COMPATIBILITY_MIN_COSINE, COMPATIBILITY_POLICY_VERSION, COMPATIBILITY_PROBE_SUITE_VERSION,
    CompatibilityProbeReference, CompatibilityProfile, CompatibilityProfileId, CompatibilityReport,
    EmbeddingEndpoint, EmbeddingEndpointError, EmbeddingMode, ProbeError,
};
pub use reliquary_vector_store::profile::compatibility_profile_id;
pub const QUERY_PROBES: [&str; 2] = [
    "continuity compatibility query: cedar river glass",
    "continuity compatibility query: violet engine station",
];
pub const DOCUMENT_PROBES: [&str; 2] = [
    "continuity compatibility document: quiet harbor satellite",
    "continuity compatibility document: copper lantern winter",
];
pub fn profile_from_endpoint(
    endpoint: &impl EmbeddingEndpoint,
) -> Result<CompatibilityProfile, ProbeError> {
    let privacy_policy = endpoint.input_privacy_policy();
    if privacy_policy > 15 {
        return Err(ProbeError::InvalidProfile(
            "unknown embedding privacy policy",
        ));
    }
    let dimensions = endpoint.dimensions();
    if dimensions == 0 {
        return Err(ProbeError::InvalidProfile("zero dimensions"));
    }
    let normalization = endpoint.normalization();
    let mut references = Vec::with_capacity(4);
    for (mode, probes) in [
        (EmbeddingMode::Query, QUERY_PROBES.as_slice()),
        (EmbeddingMode::Document, DOCUMENT_PROBES.as_slice()),
    ] {
        let inputs = probes.iter().map(|p| (*p).to_owned()).collect::<Vec<_>>();
        let vectors = endpoint.embed(mode, &inputs)?;
        validate_vectors(dimensions, normalization, &vectors, probes.len())?;
        references.extend(
            vectors
                .into_iter()
                .map(|vector| CompatibilityProbeReference { mode, vector }),
        );
    }
    let mut profile = CompatibilityProfile {
        id: CompatibilityProfileId([0; 32]),
        dimensions,
        normalization,
        probe_suite_version: COMPATIBILITY_PROBE_SUITE_VERSION,
        compatibility_policy_version: COMPATIBILITY_POLICY_VERSION + privacy_policy,
        references,
    };
    profile.id = compatibility_profile_id(&profile);
    Ok(profile)
}
pub fn verify_endpoint(
    profile: &CompatibilityProfile,
    endpoint: &impl EmbeddingEndpoint,
) -> Result<CompatibilityReport, ProbeError> {
    Ok(compare_profiles(profile, &profile_from_endpoint(endpoint)?))
}

pub fn verify_memory_endpoint(
    profile: &CompatibilityProfile,
    endpoint: &impl EmbeddingEndpoint,
) -> Result<CompatibilityReport, ProbeError> {
    Ok(compare_memory_profiles(
        profile,
        &profile_from_endpoint(endpoint)?,
    ))
}
pub fn verify_archive_endpoint(
    profile: &CompatibilityProfile,
    endpoint: &impl EmbeddingEndpoint,
) -> Result<CompatibilityReport, ProbeError> {
    Ok(compare_archive_profiles(
        profile,
        &profile_from_endpoint(endpoint)?,
    ))
}
pub fn compare_memory_profiles(
    expected: &CompatibilityProfile,
    observed: &CompatibilityProfile,
) -> CompatibilityReport {
    compare_scoped_profiles(expected, observed, |profile| {
        profile
            .compatibility_policy_version
            .saturating_sub(COMPATIBILITY_POLICY_VERSION)
            & 3
    })
}
pub fn compare_archive_profiles(
    expected: &CompatibilityProfile,
    observed: &CompatibilityProfile,
) -> CompatibilityReport {
    compare_scoped_profiles(
        expected,
        observed,
        CompatibilityProfile::archive_redaction_flags,
    )
}
fn compare_scoped_profiles(
    expected: &CompatibilityProfile,
    observed: &CompatibilityProfile,
    flags: impl Fn(&CompatibilityProfile) -> u32,
) -> CompatibilityReport {
    compare_with_policy(expected, observed, flags(expected) == flags(observed))
}
pub fn compare_profiles(
    expected: &CompatibilityProfile,
    observed: &CompatibilityProfile,
) -> CompatibilityReport {
    let policy_matches = (expected.compatibility_policy_version <= COMPATIBILITY_POLICY_VERSION
        && observed.compatibility_policy_version <= COMPATIBILITY_POLICY_VERSION)
        || expected.compatibility_policy_version == observed.compatibility_policy_version;
    compare_with_policy(expected, observed, policy_matches)
}
fn compare_with_policy(
    expected: &CompatibilityProfile,
    observed: &CompatibilityProfile,
    policy_matches: bool,
) -> CompatibilityReport {
    if expected.dimensions != observed.dimensions
        || expected.normalization != observed.normalization
        || expected.probe_suite_version != observed.probe_suite_version
        // The legacy v2 and v3 policies used the same input. New privacy policies
        // change input semantics and therefore require an exact policy match.
        || !policy_matches
        || expected.references.len() != observed.references.len()
    {
        return CompatibilityReport {
            compatible: false,
            minimum_cosine: None,
        };
    }
    let mut min = 1.0_f64;
    for (a, b) in expected.references.iter().zip(&observed.references) {
        if a.mode != b.mode {
            return CompatibilityReport {
                compatible: false,
                minimum_cosine: None,
            };
        }
        let Some(similarity) = cosine(&a.vector, &b.vector) else {
            return CompatibilityReport {
                compatible: false,
                minimum_cosine: None,
            };
        };
        min = min.min(similarity)
    }
    CompatibilityReport {
        compatible: min + 1e-12 >= COMPATIBILITY_MIN_COSINE,
        minimum_cosine: Some(min),
    }
}
pub fn validate_embedding_batch(
    profile: &CompatibilityProfile,
    vectors: &[Vec<f32>],
    expected: usize,
) -> Result<(), ProbeError> {
    validate_vectors(profile.dimensions, profile.normalization, vectors, expected)
}

/// Request one embedding batch with a hard response-byte ceiling, then verify
/// count, width, finiteness, and the endpoint's declared normalization.
pub fn embed_batch_bounded(
    endpoint: &impl EmbeddingEndpoint,
    mode: EmbeddingMode,
    inputs: &[String],
    max_response_bytes: usize,
) -> Result<Vec<Vec<f32>>, ProbeError> {
    embed_bounded_kind(endpoint, mode, inputs, max_response_bytes, false)
}

pub fn embed_archive_batch_bounded(
    endpoint: &impl EmbeddingEndpoint,
    mode: EmbeddingMode,
    inputs: &[String],
    max_response_bytes: usize,
) -> Result<Vec<Vec<f32>>, ProbeError> {
    embed_bounded_kind(endpoint, mode, inputs, max_response_bytes, true)
}
fn embed_bounded_kind(
    endpoint: &impl EmbeddingEndpoint,
    mode: EmbeddingMode,
    inputs: &[String],
    max_response_bytes: usize,
    archive: bool,
) -> Result<Vec<Vec<f32>>, ProbeError> {
    if !endpoint.supports_bounded_embedding() {
        return Err(
            EmbeddingEndpointError::InvalidConfiguration("bounded embedding unsupported").into(),
        );
    }
    let dimensions =
        usize::try_from(endpoint.dimensions()).map_err(|_| ProbeError::SizeOverflow)?;
    let expected_bytes = inputs
        .len()
        .checked_mul(dimensions)
        .and_then(|values| values.checked_mul(std::mem::size_of::<f32>()))
        .ok_or(ProbeError::SizeOverflow)?;
    if expected_bytes > max_response_bytes {
        return Err(EmbeddingEndpointError::InvalidResponse("bounded output exceeded").into());
    }
    let vectors = if archive {
        endpoint.embed_archive_bounded(mode, inputs, max_response_bytes)?
    } else {
        endpoint.embed_bounded(mode, inputs, max_response_bytes)?
    };
    validate_vectors(
        endpoint.dimensions(),
        endpoint.normalization(),
        &vectors,
        inputs.len(),
    )?;
    Ok(vectors)
}
