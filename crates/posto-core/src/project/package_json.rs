//! What Posto needs to know from a `package.json`.

use crate::jsext::parse_json;
use crate::types::ProjectIo;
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

    /// The major version of the package itself.
    pub fn major(&self) -> Option<u32> {
        first_number(self.0.get("version")?.as_str()?)
    }

    /// The first major version that the range of a dependency names, as `5` in
    /// `^5.1.0`. `None` when it names none, such as `latest`.
    pub fn major_of(&self, name: &str) -> Option<u32> {
        let groups = ["dependencies", "devDependencies", "peerDependencies"];
        let mut ranges = groups
            .iter()
            .filter_map(|group| self.0.get(group)?.get(name)?.as_str());
        ranges.find_map(first_number)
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

fn first_number(version: &str) -> Option<u32> {
    let version = version.trim_start_matches(|c: char| "^~>=<v ".contains(c));
    let digits = version.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

/// The major version of a package that the site has installed or, without it,
/// that its `package.json` asks for.
pub(crate) fn major_version(root: &str, io: &dyn ProjectIo, package: &str) -> Option<u32> {
    let read = |path: String| {
        let source = io.read_text_file_optional(&path).ok().flatten()?;
        PackageJson::parse(&source).ok()
    };
    read(format!("{root}/node_modules/{package}/package.json"))
        .and_then(|installed| installed.major())
        .or_else(|| read(format!("{root}/package.json"))?.major_of(package))
}
