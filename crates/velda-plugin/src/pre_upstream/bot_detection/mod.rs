mod arena;
mod compiler;
mod config;
mod plugin;
pub(crate) mod validation;

pub use config::{
    BotDetectionConfig, BotDetectionMode, BotDetectionPreset, BotDetectionThresholds,
    BotEscalationConfig, BotRuleConfig, BotRuleWhen,
};
pub use plugin::BotDetectionPlugin;
