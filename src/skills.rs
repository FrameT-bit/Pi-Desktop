//! Skill discovery/mutations use Pi's own SDK, without loading executable extensions.
use std::io::Write;
use std::process::{Command, Stdio};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::config::{self, Config};
use crate::state::{path_with_pi, Transport};

const HELPER: &str = include_str!("../resources/skills-manager.mjs");

#[derive(Clone)]
pub struct Context {
    pub transport: Transport,
    pub config: Config,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Skill {
    pub key: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub scope: String,
    pub source: String,
    pub origin: String,
    pub group: String,
    pub valid: bool,
    pub diagnostics: Vec<String>,
    pub cli: bool,
    pub removed: bool,
    pub editable: bool,
    pub shadowed: bool,
    pub removal: String,
}

impl Default for Skill {
    fn default() -> Self {
        Self { key: String::new(), name: String::new(), description: String::new(),
            enabled: false, scope: String::new(), source: String::new(), origin: String::new(),
            group: String::new(), valid: false, diagnostics: Vec::new(), cli: false,
            removed: false, editable: false, shadowed: false, removal: String::new() }
    }
}

impl Skill {
    pub fn group_label(&self) -> &str {
        if !self.group.is_empty() { &self.group }
        else if self.origin == "package" { "Packages" }
        else if self.scope == "project" { "Project" }
        else { "User" }
    }
}

#[derive(Default, Clone, Deserialize)]
pub struct Snapshot {
    pub items: Vec<Skill>,
    pub notice: String,
}

pub fn execute(context: &Context, mut request: Value) -> Result<Value, String> {
    request["cwd"] = json!(context.config.effective_workspace());
    request["extra"] = json!(context.config.skills.split(':').map(str::trim)
        .filter(|value| !value.is_empty()).collect::<Vec<_>>());
    request["no_skills"] = json!(context.config.no_skills);
    let mut command = match &context.transport {
        Transport::Local(local) => {
            let bin = local.bin.as_ref().ok_or("Pi is not installed")?;
            request["bin"] = json!(bin);
            request["agent"] = json!(config::pi_agent_dir());
            let mut command = Command::new("node");
            command.args(["--input-type=module", "-e", HELPER])
                .env("PATH", path_with_pi(bin)).current_dir(&local.workspace);
            command
        }
        Transport::Remote { target, .. } => {
            request["bin"] = Value::Null;
            request["agent"] = Value::Null;
            let mut command = Command::new("ssh");
            command.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=8",
                "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"])
                .arg(target).arg(format!(
                    "export PATH=\"$HOME/.local/node22/bin:$HOME/.local/node/bin:$HOME/.local/bin:$PATH\"; node --input-type=module -e {}",
                    shell_quote(HELPER)));
            command
        }
        Transport::Missing { expected } => return Err(format!("Pi was not found: {expected}")),
    };
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .spawn().map_err(|error| format!("Cannot start the Pi skill manager: {error}"))?;
    if let Some(mut input) = child.stdin.take() {
        input.write_all(request.to_string().as_bytes()).map_err(|error| error.to_string())?;
    }
    let output = child.wait_with_output().map_err(|error| error.to_string())?;
    let response = String::from_utf8_lossy(&output.stdout).lines().rev()
        .find_map(|line| serde_json::from_str::<Value>(line).ok());
    match response {
        Some(value) if value["ok"] == true && output.status.success() => Ok(value["data"].clone()),
        Some(value) => Err(value["error"].as_str().unwrap_or("Skill operation failed").to_string()),
        None => Err(format!("Pi skill manager: {}", String::from_utf8_lossy(&output.stderr)
            .lines().take(6).collect::<Vec<_>>().join("\n"))),
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_source_cannot_escape_its_quoted_argument() {
        assert_eq!(shell_quote("a'b\nc"), "'a'\\''b\nc'");
    }
    #[test]
    fn grouping_does_not_lose_source_identity() {
        let mut item = Skill { key: "/user/skills/test/SKILL.md".into(), scope: "project".into(), ..Skill::default() };
        assert_eq!(item.group_label(), "Project");
        item.group = "Writing".into();
        assert_eq!(item.group_label(), "Writing");
        assert_eq!(item.key, "/user/skills/test/SKILL.md");
    }
}
