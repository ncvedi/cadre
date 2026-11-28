//! A conservative detector for material non-public information at ingestion.
//!
//! It does not decide what is MNPI; it decides what compliance must see.
//! Anything from an expert network or channel check, or text that says it is
//! confidential, embargoed, under NDA or not yet public, is labeled
//! `restricted` and reported. False positives are cheap (a label and a review);
//! false negatives are not.

const SOURCE_KINDS: &[&str] = &["expert_call", "channel_check"];

const PHRASES: &[&str] = &[
    "expert call",
    "expert network",
    "expert interview",
    "channel check",
    "material non-public",
    "material nonpublic",
    "mnpi",
    "not yet public",
    "not been made public",
    "not publicly announced",
    "not been announced",
    "before it is announced",
    "ahead of the announcement",
    "embargoed",
    "under embargo",
    "under nda",
    "subject to nda",
    "non-disclosure agreement",
    "strictly confidential",
    "confidential - do not distribute",
    "do not distribute",
    "inside information",
    "insider information",
    "wall-crossed",
    "wall crossed",
    "over the wall",
    "draft 10-q",
    "draft 10-k",
    "draft earnings release",
    "pre-release",
];

/// Why this document should be treated as possible MNPI, or None.
pub fn detect(kind: &str, text: &str) -> Option<String> {
    if SOURCE_KINDS.contains(&kind) {
        return Some(format!("source kind {kind}"));
    }
    let lower = text.to_lowercase();
    PHRASES
        .iter()
        .find(|p| lower.contains(*p))
        .map(|p| format!("mentions \"{p}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_expert_material_and_embargo_language() {
        assert!(detect("expert_call", "anything").is_some());
        assert!(detect(
            "note",
            "Notes from an Expert Network call with a former buyer"
        )
        .is_some());
        assert!(detect(
            "note",
            "The deal has NOT YET PUBLIC status; embargoed until Monday"
        )
        .is_some());
        assert!(detect(
            "filing",
            "Revenue was $35.1 billion, up 94% from a year ago."
        )
        .is_none());
    }
}
