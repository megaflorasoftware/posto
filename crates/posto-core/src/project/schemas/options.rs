//! What a library's config is given, read without running it.

use crate::js::ast::ExportName;
use crate::js::eval::{Evaluator, Value};
use crate::js::modules::join_path;
use crate::project::schemas::content_config::site_path;

const PATHS: &[&str] = &["path", "node:path", "path/posix", "pathe", "ufo"];

/// The path that a value stands for: text, a file URL, or what `path.join()`
/// makes of those. `root` is where the site's tools run.
fn path_of<'a>(evaluator: &Evaluator<'_, 'a>, root: &str, value: &Value<'a>) -> Option<String> {
    evaluator.step(None, || {
        if let Some(text) = evaluator.text(value) {
            return Some(text);
        }
        let (callee, args) = match value {
            Value::Call(callee, args) => (callee, args.as_slice()),
            Value::External(name) => (name, &[][..]),
            value => return evaluator.file_url(value),
        };
        let mut paths = args
            .iter()
            .map(|arg| path_of(evaluator, root, &evaluator.value(arg)));
        let names: Vec<&str> = callee.path.iter().map(String::as_str).collect();
        match (callee.package.as_str(), names.as_slice()) {
            // The config is in the site's own folder.
            ("" | "process" | "node:process", ["process", "cwd"] | ["cwd"] | ["__dirname"]) => {
                Some(root.to_string())
            }
            (_, [.., "fileURLToPath"]) => paths.next()?,
            (package, [.., name @ ("resolve" | "join" | "normalize" | "joinURL")])
                if PATHS.contains(&package) =>
            {
                let start = match *name {
                    "resolve" => root.to_string(),
                    _ => paths.next()??,
                };
                paths.try_fold(start, |folder, path| {
                    let path = path?;
                    Some(
                        match path.strip_prefix('/').filter(|_| *name != "resolve") {
                            Some(inside) => join_path(&folder, inside),
                            None => join_path(&folder, &path),
                        },
                    )
                })
            }
            _ => None,
        }
    })
}

/// A folder of the site at `root`, relative to it. `Some(Err)` when it's outside,
/// and `None` when it can't be read.
pub(crate) fn site_folder<'a>(
    evaluator: &Evaluator<'_, 'a>,
    root: &str,
    value: &Value<'a>,
) -> Option<Result<String, ()>> {
    let path = path_of(evaluator, root, value)?;
    if !path.starts_with('/') {
        return Some(site_path(&path).ok_or(()));
    }
    let path = join_path("", &path);
    let inside = path
        .strip_prefix(root)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'));
    Some(inside.and_then(site_path).ok_or(()))
}

/// Text, or a list of it.
pub(crate) fn texts<'a>(evaluator: &Evaluator<'_, 'a>, value: &Value<'a>) -> Option<Vec<String>> {
    if let Some(text) = evaluator.text(value) {
        return Some(vec![text]);
    }
    let items = evaluator.list(value)?;
    items.iter().map(|item| evaluator.text(item)).collect()
}

/// An option of the config at `path`, which gives it to a function of this name.
/// Without a default export, the module itself is the config.
pub(crate) fn config_option<'a>(
    evaluator: &Evaluator<'_, 'a>,
    path: &str,
    define: &str,
    option: &str,
) -> Option<Value<'a>> {
    let exported = match evaluator.export(path, &ExportName::Default) {
        Some(Value::Call(callee, args))
            if callee.path.last().is_some_and(|name| name == define) =>
        {
            evaluator.value(args.first()?)
        }
        Some(exported) => exported,
        None => return evaluator.export(path, &ExportName::Named(option.into())),
    };
    evaluator.properties(&exported)?.get(option).cloned()
}
