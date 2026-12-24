//! Compiles Svelte with rsvelte.

use std::sync::LazyLock;

use anyhow::{Result, anyhow, ensure};
use regex::Regex;
use rsvelte_kernel::computation::database::DocumentContext;
use rsvelte_kernel::computation::registry::Registry;
use rsvelte_kernel::computation::task::{Task, TaskOutput};
use rsvelte_kernel::diagnostics::{Diagnostic, Severity};
use rsvelte_kernel::source::document::Document;
use rsvelte_svelte_compile::{CompileModule, CompileOptions, Target};

pub struct Compiled {
    pub js: String,
    pub css: Option<String>,
    pub warnings: Vec<String>,
}

/// Compiles a component. `name` is its path: messages show it, and its scoped class derives from it.
pub fn compile(name: &str, source: &str) -> Result<Compiled> {
    static STYLE_LANG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"<style\b[^>]*\slang\s*=\s*["']?([\w-]+)"#).unwrap());
    // The compiler would read it as CSS, and quietly get it wrong.
    if let Some(lang) = STYLE_LANG.captures(source) {
        let lang = &lang[1];
        ensure!(
            matches!(lang, "css" | "postcss"),
            "{name}: `<style lang=\"{lang}\">` is not supported, only CSS (which can nest rules)"
        );
    }
    let options = CompileOptions { filename: name.to_owned(), ..CompileOptions::default() };
    let result = rsvelte_svelte_compile::compile(source, &options)
        .map_err(|error| anyhow!(render(name, source, &error)))?;
    Ok(Compiled {
        js: result.js.code,
        css: result.css.map(|css| css.code),
        warnings: result.warnings.iter().map(|w| render(name, source, w)).collect(),
    })
}

/// Compiles a `.svelte.js` or `.svelte.ts` module.
pub fn compile_module(name: &str, source: &str) -> Result<String> {
    let document = Document::new(name.to_owned(), source.to_owned())
        .map_err(|error| anyhow!("{name}: {error:?}"))?;
    let mut registry = Registry::new();
    rsvelte_svelte_compile::register(&mut registry);
    let context = DocumentContext::new(&document, registry.artifacts());
    let mut out = TaskOutput::default();
    CompileModule { target: Target::Client, dev: false }.run(&context, &mut out);

    if let Some(error) = out.diagnostics.iter().find(|d| d.severity == Severity::Error) {
        return Err(anyhow!(render(name, source, error)));
    }
    let js = out.files.into_iter().find(|file| file.name == "js");
    Ok(js.ok_or_else(|| anyhow!("{name}: the compiler gave no output"))?.text)
}

/// ```text
/// deck.svelte:2:5: message (code)
///   2 | the line
///     |     ^
/// ```
fn render(name: &str, source: &str, diagnostic: &Diagnostic) -> String {
    let at = (diagnostic.span.start_offset as usize).min(source.len());
    let start = source[..at].rfind('\n').map_or(0, |newline| newline + 1);
    let line = source[..at].matches('\n').count() + 1;
    let text = source[start..].lines().next().unwrap_or_default();
    let column = source[start..at].chars().count() + 1;
    // Tabs stay tabs, so that the caret lines up.
    let indent: String =
        source[start..at].chars().map(|c| if c == '\t' { '\t' } else { ' ' }).collect();
    let gutter = " ".repeat(line.to_string().len());
    // The second line of a message is a link that repeats the code.
    let message = diagnostic.message.lines().next().unwrap_or_default();
    format!(
        "{name}:{line}:{column}: {message} ({})\n  {line} | {text}\n  {gutter} | {indent}^",
        diagnostic.code
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_point_at_the_source() {
        let error =
            compile("deck.svelte", "<p>ok</p>\n\t<p>{#if}</p>\n").err().unwrap().to_string();
        assert!(error.starts_with("deck.svelte:2:"), "{error}");
        assert!(error.contains("  2 | \t<p>{#if}</p>\n"), "{error}");
    }

    #[test]
    fn other_style_languages_are_refused() {
        assert!(
            compile("a.svelte", "<p>x</p><style lang=\"scss\">p { a { b: c } }</style>").is_err()
        );
        assert!(compile("a.svelte", "<p>x</p><style lang='postcss'>p { top: 0 }</style>").is_ok());
    }

    #[test]
    fn modules_can_use_types_and_runes() {
        let js =
            compile_module("s.svelte.ts", "export const s = $state({ n: 1 as number });").unwrap();
        assert!(js.contains("$.proxy") && !js.contains("as number"), "{js}");
    }
}
