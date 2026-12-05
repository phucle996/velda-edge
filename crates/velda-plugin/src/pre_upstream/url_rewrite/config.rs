use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathRewriteRule {
    pub find: String,
    pub replace: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum QueryRewriteMode {
    #[default]
    Keep,
    Drop,
    Replace,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UrlRewriteConfig {
    pub path_rules: Vec<PathRewriteRule>,
    pub query_mode: QueryRewriteMode,
    pub query_replace: Option<String>,
    pub remove_params: Vec<String>,
    pub query_append: Option<String>,
}
