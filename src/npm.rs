//! The npm packages inside the binary, and Node's rules for finding a module in them.
//!
//! An embedded file is named `<package>/<path>`, such as `svelte/src/index-client.js`.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{LazyLock, OnceLock};

use anyhow::{Context, Result, bail};
use serde_json::Value;

static ARCHIVES: &[(&str, &[u8])] = &include!(concat!(env!("OUT_DIR"), "/archives.rs"));

/// An archive, unpacked on first use: most builds need no more than a few of them.
type Lazy = (&'static [u8], OnceLock<Package>);

static PACKAGES: LazyLock<HashMap<&str, Lazy>> = LazyLock::new(|| {
    ARCHIVES.iter().map(|&(name, bytes)| (name, (bytes, OnceLock::new()))).collect()
});

/// The `exports` conditions that hold, in a browser production build.
const CONDITIONS: &[&str] = &["svelte", "browser", "module", "import", "production", "default"];

struct Package {
    files: HashMap<String, Vec<u8>>,
    manifest: Value,
}

fn package(name: &str) -> Option<&'static Package> {
    let (archive, package) = PACKAGES.get(name)?;
    Some(package.get_or_init(|| unpack(archive).expect("the embedded archives are valid")))
}

fn unpack(archive: &[u8]) -> Result<Package> {
    let decoder = ruzstd::decoding::StreamingDecoder::new(archive)?;
    let mut files = HashMap::new();
    for entry in tar::Archive::new(decoder).entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_str().context("a path is not UTF-8")?.to_owned();
        let mut content = Vec::new();
        entry.read_to_end(&mut content)?;
        files.insert(path, content);
    }
    let manifest = serde_json::from_slice(&files["package.json"])?;
    Ok(Package { files, manifest })
}

pub fn names() -> impl Iterator<Item = &'static str> {
    ARCHIVES.iter().map(|(name, _)| *name)
}

/// `@scope/name/rest` → (`@scope/name`, `rest`).
pub fn split(path: &str) -> (&str, &str) {
    let skip = if path.starts_with('@') { path.find('/').map_or(0, |at| at + 1) } else { 0 };
    match path[skip..].find('/') {
        Some(at) => (&path[..skip + at], &path[skip + at + 1..]),
        None => (path, ""),
    }
}

pub fn contains_package(specifier: &str) -> bool {
    PACKAGES.contains_key(split(specifier).0)
}

pub fn read(path: &str) -> Option<&'static [u8]> {
    let (name, file) = split(path);
    package(name)?.files.get(file).map(Vec::as_slice)
}

pub fn read_text(path: &str) -> Result<&'static str> {
    let bytes = read(path).with_context(|| format!("{path} is not in the binary"))?;
    Ok(std::str::from_utf8(bytes)?)
}

/// The license files of one package, as `(file name, text)`.
pub fn licenses(name: &str) -> Vec<(&'static str, &'static str)> {
    let Some(package) = package(name) else { return Vec::new() };
    let mut found: Vec<_> = (package.files.iter())
        .filter(|(path, _)| path.starts_with("LICENSE"))
        .filter_map(|(path, content)| Some((path.as_str(), std::str::from_utf8(content).ok()?)))
        .collect();
    found.sort_unstable();
    found
}

/// Whether the package says that importing its modules only for their exports is enough.
pub fn is_side_effect_free(path: &str) -> bool {
    let (name, _) = split(path);
    // Animotion's components say nothing, but only define things.
    name == "@animotion/core"
        || package(name).is_some_and(|p| p.manifest["sideEffects"] == Value::Bool(false))
}

/// Finds a bare specifier, such as `svelte/motion`.
pub fn resolve(specifier: &str) -> Result<String> {
    let (name, rest) = split(specifier);
    let package = package(name).with_context(|| format!("{name} is not in the binary"))?;
    let subpath = if rest.is_empty() { ".".to_owned() } else { format!("./{rest}") };

    let target = match &package.manifest["exports"] {
        Value::Null if rest.is_empty() => ["module", "main"]
            .iter()
            .find_map(|field| package.manifest[*field].as_str())
            .map(str::to_owned),
        Value::Null => Some(rest.to_owned()),
        exports => lookup(exports, &subpath),
    };
    let target = target.with_context(|| format!("{name} has no export {subpath}"))?;
    find(package, target.trim_start_matches("./"))
        .map(|file| format!("{name}/{file}"))
        .with_context(|| format!("{specifier}: {target} is not in the binary"))
}

/// Finds what an embedded module imports: a relative path, a `#` import or a bare specifier.
pub fn resolve_from(importer: &str, specifier: &str) -> Result<String> {
    let (name, file) = split(importer);
    let package = package(name).with_context(|| format!("{name} is not in the binary"))?;
    let target = if specifier.starts_with('#') {
        lookup(&package.manifest["imports"], specifier)
            .with_context(|| format!("{name} has no import {specifier}"))?
    } else if specifier.starts_with('.') {
        let mut path: Vec<&str> = file.split('/').collect();
        path.pop();
        for part in specifier.split('/') {
            match part {
                "." => {}
                ".." => drop(path.pop()),
                part => path.push(part),
            }
        }
        path.join("/")
    } else {
        return resolve(specifier);
    };
    match find(package, target.trim_start_matches("./")) {
        Some(file) => Ok(format!("{name}/{file}")),
        None => bail!("{importer} imports {specifier}, which is not in the binary"),
    }
}

fn find(package: &Package, path: &str) -> Option<String> {
    ["", ".js", ".mjs", "/index.js"]
        .iter()
        .map(|suffix| format!("{path}{suffix}"))
        .find(|path| package.files.contains_key(path))
}

/// Reads an `exports` or `imports` map: exact keys first, then `*` patterns.
fn lookup(map: &Value, key: &str) -> Option<String> {
    let Some(entries) = map.as_object().filter(|m| m.keys().any(|k| k.starts_with(['.', '#'])))
    else {
        // `"exports": "./index.js"` or conditions alone stand for `.`.
        return (key == ".").then(|| condition(map)).flatten().map(str::to_owned);
    };
    if let Some(target) = entries.get(key) {
        return condition(target).map(str::to_owned);
    }
    entries
        .iter()
        .filter_map(|(pattern, target)| {
            let (prefix, suffix) = pattern.split_once('*')?;
            let star = key.strip_prefix(prefix)?.strip_suffix(suffix)?;
            Some((prefix.len(), condition(target)?.replace('*', star)))
        })
        .max_by_key(|(specificity, _)| *specificity)
        .map(|(_, target)| target)
}

fn condition(target: &Value) -> Option<&str> {
    match target {
        Value::String(path) => Some(path),
        Value::Object(map) => (map.iter())
            .filter(|(name, _)| CONDITIONS.contains(&name.as_str()))
            .find_map(|(_, target)| condition(target)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_like_node() {
        for (specifier, file) in [
            ("svelte", "svelte/src/index-client.js"),
            ("svelte/motion", "svelte/src/motion/index.js"),
            ("svelte/store", "svelte/src/store/index-client.js"),
            ("svelte/internal/client", "svelte/src/internal/client/index.js"),
            ("esm-env", "esm-env/index.js"),
            ("esm-env/browser", "esm-env/true.js"),
            ("esm-env/development", "esm-env/false.js"),
            ("@animotion/core", "@animotion/core/dist/index.js"),
            ("@animotion/core/theme", "@animotion/core/dist/styles/theme.css"),
            ("@shikijs/langs/ts", "@shikijs/langs/dist/ts.mjs"),
            ("reveal.js/reveal.css", "reveal.js/dist/reveal.css"),
            ("d3-interpolate", "d3-interpolate/dist/d3-interpolate.mjs"),
        ] {
            assert_eq!(resolve(specifier).unwrap(), file, "{specifier}");
        }
        assert!(resolve("svelte/nope").is_err());
    }

    #[test]
    fn resolves_relative_imports() {
        let from = "@animotion/core/dist/components/code.svelte";
        let found = resolve_from(from, "../styles/shiki.css").unwrap();
        assert_eq!(found, "@animotion/core/dist/styles/shiki.css");
        assert!(resolve_from(from, "./nope.js").is_err());
    }

    /// A generated file and the runtime it calls must come from the same version of Svelte.
    #[test]
    fn svelte_matches_the_compiler() {
        let manifest = &package("svelte").unwrap().manifest;
        assert_eq!(manifest["version"], rsvelte_svelte_compile::VERSION);
    }
}
