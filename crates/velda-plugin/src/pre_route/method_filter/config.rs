use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodFilterConfig {
    pub allowed_methods: Vec<String>,
}
