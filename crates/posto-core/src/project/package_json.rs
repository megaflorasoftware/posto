//! What Posto needs to know from a `package.json`.

use crate::jsext::parse_json;
use serde_json::Value;

pub struct PackageJson(Value);

impl PackageJson {
    pub fn parse(source: &str) -> Result<Self, String> {
        parse_json(source)
            .map(Self)
            .map_err(|error| format!("Invalid package.json: {error}"))
    }

    pub fn dependencies(&self) -> impl Iterator<Item = &str> {
        ["dependencies", "devDependencies", "peerDependencies"]
            .iter()
            .filter_map(|group| self.0.get(group)?.as_object())
            .flat_map(|group| group.keys().map(String::as_str))
    }

    pub fn depends_on(&self, name: &str) -> bool {
        self.dependencies().any(|dependency| dependency == name)
    }

    /// The name in `packageManager`, which is written like `pnpm@10.4.0`.
    pub fn package_manager(&self) -> Option<&str> {
        self.0.get("packageManager")?.as_str()?.split('@').next()
    }

    /// Whether it's the root of an npm, Yarn or Bun workspace.
    pub fn has_workspaces(&self) -> bool {
        self.0.get("workspaces").is_some()
    }

    /// What the scripts run, in order.
    pub fn scripts(&self) -> impl Iterator<Item = &str> {
        let scripts = self.0.get("scripts").and_then(Value::as_object);
        scripts
            .into_iter()
            .flatten()
            .filter_map(|(_, script)| script.as_str())
    }

    /// The script that starts the site's dev server.
    pub fn dev_script(&self) -> Option<&str> {
        let scripts = self.0.get("scripts")?;
        ["dev", "start"]
            .iter()
            .filter_map(|name| scripts.get(name)?.as_str())
            .find(|script| !script.trim().is_empty())
    }
}
