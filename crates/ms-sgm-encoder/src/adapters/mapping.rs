use crate::ir::Domain;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum DomainRule {
    Gc,
    Ss,
}

impl DomainRule {
    pub fn to_domain(&self) -> Domain {
        match self {
            DomainRule::Gc => Domain::Gc,
            DomainRule::Ss => Domain::Ss,
        }
    }
}

impl Default for DomainRule {
    fn default() -> Self {
        DomainRule::Ss
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct DomainPolicy {
    #[serde(default)]
    pub default_domain: DomainRule,
    #[serde(default)]
    pub by_field: BTreeMap<String, DomainRule>,
}

impl DomainPolicy {
    pub fn domain_for(&self, field: &str) -> Domain {
        self.by_field
            .get(field)
            .unwrap_or(&self.default_domain)
            .to_domain()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InputLayout {
    pub circuit: String,
    pub n1: u32,
    pub n2: u32,
    pub n3: u32,
    #[serde(default = "default_layout_mapping")]
    pub mapping: String,
}

fn default_layout_mapping() -> String {
    "load_arg0_words_le_to_party_input_bits".into()
}
