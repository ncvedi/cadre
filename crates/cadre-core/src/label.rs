use serde::{Deserialize, Serialize};

/// Data classification label. Ordered: a higher label is more restricted.
///
/// Labels travel with data: tasks, memory entries, messages, events, agent
/// contexts and prompt-cache prefixes all carry one. An agent may read data at
/// or below its clearance, and everything an agent writes inherits the highest
/// label it has seen (see `Agent::max_label`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum Classification {
    Public = 0,
    #[default]
    Internal = 1,
    Confidential = 2,
    /// Material non-public information, restricted names, walled-off data.
    Restricted = 3,
}

impl Classification {
    pub const ALL: [Classification; 4] = [
        Classification::Public,
        Classification::Internal,
        Classification::Confidential,
        Classification::Restricted,
    ];

    pub fn from_i16(v: i16) -> Self {
        match v {
            i16::MIN..=0 => Classification::Public,
            1 => Classification::Internal,
            2 => Classification::Confidential,
            _ => Classification::Restricted,
        }
    }

    pub fn as_i16(self) -> i16 {
        self as i16
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Classification::Public => "public",
            Classification::Internal => "internal",
            Classification::Confidential => "confidential",
            Classification::Restricted => "restricted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == s)
    }
}

impl std::fmt::Display for Classification {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_and_round_trip() {
        assert!(Classification::Restricted > Classification::Internal);
        for c in Classification::ALL {
            assert_eq!(Classification::from_i16(c.as_i16()), c);
            assert_eq!(Classification::parse(c.as_str()), Some(c));
        }
        assert_eq!(Classification::from_i16(99), Classification::Restricted);
    }
}
