//! Opt-in, child-process-only Pi compaction settings.
use crate::config::Config;

pub const RUNTIME: &str = include_str!("../resources/compaction-runtime.mjs");

pub fn preferences(config: &Config) -> String {
    serde_json::json!({
        "trigger": config.compaction_trigger,
        "model": config.compaction_model,
        "thinking": config.compaction_thinking.as_str(),
    }).to_string()
}
