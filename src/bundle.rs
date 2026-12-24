//! Builds a deck into one file.

use std::collections::HashSet;
use std::fmt::Write;
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use rolldown::plugin::Plugin;
use rolldown::{
    Bundler, BundlerOptions, CodeSplittingMode, OutputFormat, Platform, RawMinifyOptions,
};
use rolldown_common::{Output, SharedModuleInfoDashMap};
use rolldown_error::{BatchedBuildDiagnostic, EventKind};

use crate::css::{self, Placeholder, Stylesheets};
use crate::deck::{Deck, Extras, Sources};
use crate::plugin::{AnimotionPlugin, ENTRY, Found, Target, embedded};

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub extras: Extras,
    pub minify: bool,
    /// For the development server.
    pub dev: bool,
}

#[derive(Debug)]
pub struct Built {
    pub code: String,
    pub warnings: Vec<String>,
}

pub async fn build(deck: &Deck, target: Target, options: &Options) -> Result<Built> {
    let sources = Arc::new(Sources::scan(deck, &options.extras)?);
    let found = Arc::new(Mutex::new(Found::default()));
    let plugin = AnimotionPlugin {
        deck: deck.clone(),
        sources: Arc::clone(&sources),
        target,
        found: Arc::clone(&found),
    };
    let mut bundler = Bundler::with_plugins(
        BundlerOptions {
            input: Some(vec![ENTRY.to_owned().into()]),
            cwd: Some(deck.dir().to_owned()),
            platform: Some(Platform::Browser),
            format: Some(OutputFormat::Esm),
            code_splitting: Some(CodeSplittingMode::Bool(false)),
            minify: Some(RawMinifyOptions::Bool(options.minify)),
            define: Some(
                [
                    ("import.meta.hot", "undefined".to_owned()),
                    ("__ANIMOTION_DEV__", options.dev.to_string()),
                ]
                .map(|(name, value)| (name.to_owned(), value))
                .into_iter()
                .collect(),
            ),
            ..BundlerOptions::default()
        },
        vec![AnimotionPlugin::new_shared(plugin)],
    )
    .map_err(|errors| describe(&errors, &found))?;

    let output = bundler.generate().await.map_err(|errors| describe(&errors, &found))?;
    // The bundler leaves these in the output with a warning, for the browser to fail on.
    let (missing, others): (Vec<_>, Vec<_>) =
        output.warnings.into_iter().partition(|warning| is_unresolved(&warning.kind()));
    if !missing.is_empty() {
        return Err(describe(&missing.into(), &found));
    }
    let [Output::Chunk(chunk)] = &output.assets[..] else {
        bail!("expected one chunk, got {}", output.assets.len());
    };

    let mut found = std::mem::take(&mut *found.lock().unwrap());
    found
        .warnings
        .extend(others.iter().map(|warning| warning.to_diagnostic().convert_to_string(false)));
    let kept: HashSet<&str> = chunk.modules.keys.iter().map(|id| id.raw_id()).collect();
    let modules = styled_modules(&bundler.module_infos(), &kept, &found);
    let styles = css::build(&modules, &found, &sources, target, options.minify)?;

    let code = fill(&chunk.code, &styles)?;
    let code = match target {
        Target::Component => code,
        Target::Page => page(deck, &styles.shadow, &code),
    };
    Ok(Built { code, warnings: found.warnings })
}

/// The modules with CSS that takes effect, dependencies first, as a browser would run them.
fn styled_modules(
    infos: &SharedModuleInfoDashMap,
    kept: &HashSet<&str>,
    found: &Found,
) -> Vec<String> {
    struct Walk<'a> {
        infos: &'a SharedModuleInfoDashMap,
        kept: &'a HashSet<&'a str>,
        found: &'a Found,
        seen: HashSet<String>,
        styled: Vec<String>,
    }

    impl Walk<'_> {
        /// `used`: whether some importer's code is in the output.
        fn visit(&mut self, id: &str, used: bool) {
            let is_css = id.ends_with(".css");
            // An unused component may still lead to used ones, but its own styles are dead.
            let used = if is_css { used } else { self.kept.contains(id) || embedded(id).is_none() };
            if (is_css && !used) || !self.seen.insert(id.to_owned()) {
                return;
            }
            let info = self.infos.get(id).map(|info| info.clone());
            for info in info.iter() {
                for import in info.imported_ids.iter().chain(info.dynamically_imported_ids.iter()) {
                    self.visit(import.raw_id(), used);
                }
            }
            if used && self.found.styles.contains_key(id) {
                self.styled.push(id.to_owned());
            }
        }
    }

    let mut walk = Walk { infos, kept, found, seen: HashSet::new(), styled: Vec::new() };
    for entry in infos.iter().filter(|info| info.is_entry) {
        walk.visit(entry.id.raw_id(), true);
    }
    walk.styled
}

/// Puts the CSS where its tokens are. The minifier may have changed their quotes.
fn fill(code: &str, styles: &Stylesheets) -> Result<String> {
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"["'`]__ANIMOTION_(\w+?)__["'`]"#).unwrap());
    let mut out = String::with_capacity(code.len());
    let mut end = 0;
    for token in TOKEN.captures_iter(code) {
        let place = token.get(0).context("group 0 always matches")?;
        let css = Placeholder::ALL
            .iter()
            .find(|css| css.export() == &token[1])
            .with_context(|| format!("unknown token {}", place.as_str()))?
            .css(styles);
        out.push_str(&code[end..place.start()]);
        out.push_str(&serde_json::to_string(css)?);
        end = place.end();
    }
    out.push_str(&code[end..]);
    Ok(out)
}

fn page(deck: &Deck, css: &str, js: &str) -> String {
    let title = deck.name.replace('-', " ");
    // Inside a script, only these can end it early. Both escapes mean the same in a string, a
    // template and a regular expression, the only places they can be.
    let js = js.replace("</script", r"<\/script").replace("<!--", r"<\!--");
    let css = css.replace("</style", r"<\/style");
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>{title}</title>\n<style>{css}</style>\n</head>\n<body>\n\
         <script type=\"module\">{js}</script>\n</body>\n</html>\n"
    )
}

fn is_unresolved(kind: &EventKind) -> bool {
    matches!(kind, EventKind::UnresolvedImport | EventKind::ResolveError)
}

/// The plugin's own errors are the cause of the bundler's, and read better.
fn describe(errors: &BatchedBuildDiagnostic, found: &Mutex<Found>) -> anyhow::Error {
    let own = std::mem::take(&mut found.lock().unwrap().errors);
    if !own.is_empty() {
        return anyhow!(own.join("\n\n"));
    }
    let mut out = String::new();
    let mut unresolved = false;
    for error in errors.iter() {
        unresolved |= is_unresolved(&error.kind());
        let _ = writeln!(out, "{}", error.to_diagnostic().convert_to_string(false).trim_end());
    }
    if unresolved {
        out.push_str(
            "\nPackages other than Svelte and Animotion's own are not in the binary. Import one by \
             its URL, such as\n`https://esm.sh/d3-scale@4`, and the reader's browser loads it.",
        );
    }
    anyhow!(out.trim_end().to_owned())
}
