//! Turns the CSS of a build into stylesheets: Animotion's defaults, then every module's own CSS,
//! through Tailwind and Lightning CSS.

use std::collections::BTreeSet;
use std::convert::Infallible;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

use anyhow::{Context, Result, anyhow};
use lightningcss::rules::{CssRule, CssRuleList};
use lightningcss::selector::{Component, Selector};
use lightningcss::stylesheet::{MinifyOptions, ParserOptions, PrinterOptions, StyleSheet};
use lightningcss::targets::{Browsers, Targets};
use lightningcss::traits::ToCss;
use lightningcss::values::length::LengthValue;
use lightningcss::visit_types;
use lightningcss::visitor::{Visit, VisitTypes, Visitor};
use regex::{Captures, Regex};

use crate::deck::Sources;
use crate::plugin::{Found, Target};
use crate::{assets, npm, tailwind};

const BASE: &str = include_str!("../runtime/base.css");
const PRESENTATION: &str = include_str!("../runtime/presentation.css");

/// The stylesheets of a build. A page has `shadow` alone, in a `<style>`.
#[derive(Debug, Default)]
pub struct Stylesheets {
    /// The component's own styles.
    pub shadow: String,
    /// What only works in the document.
    pub document: String,
    /// What only works in the document, and is only wanted there during a view transition.
    pub transitions: String,
}

/// The CSS depends on which modules the bundler keeps, so the JavaScript is bundled with a token
/// where each stylesheet goes.
#[derive(Clone, Copy, Debug)]
pub enum Placeholder {
    Shadow,
    Document,
    Transitions,
}

impl Placeholder {
    pub const ALL: [Self; 3] = [Self::Shadow, Self::Document, Self::Transitions];

    pub fn export(self) -> &'static str {
        match self {
            Self::Shadow => "shadowCss",
            Self::Document => "documentCss",
            Self::Transitions => "transitionCss",
        }
    }

    pub fn token(self) -> String {
        format!("__ANIMOTION_{}__", self.export())
    }

    pub fn css(self, stylesheets: &Stylesheets) -> &str {
        match self {
            Self::Shadow => &stylesheets.shadow,
            Self::Document => &stylesheets.document,
            Self::Transitions => &stylesheets.transitions,
        }
    }
}

/// `modules` are the IDs of the modules with CSS, in the order they take effect.
pub fn build(
    modules: &[String],
    found: &Found,
    sources: &Sources,
    target: Target,
    minify: bool,
) -> Result<Stylesheets> {
    let inlined = Mutex::new(Vec::new());
    let imports = |own: bool| -> String {
        (modules.iter().enumerate())
            .filter(|(_, id)| crate::plugin::embedded(id).is_none() == own)
            .map(|(i, _)| format!("@import 'animotion:{i}';\n"))
            .collect()
    };
    // Each overrides what is before it: Reveal's styles, Animotion's theme, the deck's own CSS.
    let mut entry = format!("@import 'animotion:base';\n{}", imports(false));
    if sources.mentions("Presentation") {
        entry.push_str("@import 'animotion:presentation';\n");
        entry.push_str(&fonts(sources));
    }
    entry.push_str(&imports(true));

    let load = |id: &str, base: &str| -> Result<(String, String)> {
        // `base` is the directory of the importing file, or its package for an embedded one.
        let (css, base) = match id.strip_prefix("animotion:") {
            Some("base") => (BASE.to_owned(), "npm:animotion-runtime".to_owned()),
            Some("presentation") => (PRESENTATION.to_owned(), "npm:animotion-runtime".to_owned()),
            Some(index) => {
                let module = &modules[index.parse::<usize>()?];
                (found.styles[module].clone(), dir_of(module))
            }
            None => import(id, base)?,
        };
        Ok((inline_urls(&css, &base, &inlined)?, base))
    };
    let mut candidates = BTreeSet::new();
    for text in sources.files.values() {
        tailwind::candidates(text, &mut candidates);
    }
    // The one Animotion component with classes for Tailwind to find.
    if sources.mentions("Slides") {
        let slides = npm::read_text("@animotion/core/dist/components/slides.svelte")?;
        tailwind::candidates(slides, &mut candidates);
    }
    let css = tailwind::compile(&entry, candidates, &load)?;

    let mut stylesheets = split(&css, target, minify)?;
    let inlined = inlined.into_inner().unwrap();
    for sheet in [&mut stylesheets.shadow, &mut stylesheets.document, &mut stylesheets.transitions]
    {
        static TOKEN: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"animotion-file-(\d+)").unwrap());
        let filled = TOKEN.replace_all(sheet, |c: &Captures| {
            let index: usize = c[1].parse().expect("the pattern is a number");
            inlined[index].clone()
        });
        *sheet = filled.into_owned();
    }
    Ok(stylesheets)
}

/// Fonts are inlined, so leave out what the sources cannot need.
fn fonts(sources: &Sources) -> String {
    let mut out = String::new();
    let mut add = |file: &str| out.push_str(&format!("@import '@fontsource/{file}.css';\n"));
    add("atkinson-hyperlegible/latin-400");
    if sources.has_char_in('\u{100}'..='\u{2ba}') || sources.has_char_in('\u{1e00}'..='\u{1eff}') {
        add("atkinson-hyperlegible/latin-ext-400");
    }
    if ["Code", "code", "pre", "Monaspace"].iter().any(|word| sources.mentions(word)) {
        add("monaspace-neon/latin-400");
    }
    out
}

/// The base of what a module's CSS imports.
fn dir_of(id: &str) -> String {
    match crate::plugin::embedded(id) {
        Some(path) => format!("npm:{path}"),
        None => {
            Path::new(id).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
        }
    }
}

fn import(id: &str, base: &str) -> Result<(String, String)> {
    // The defaults already have Tailwind's theme and utilities. A second copy would double them.
    if id == "tailwindcss" || id == "tailwindcss/index.css" {
        return Ok((
            "@layer base { @import 'tailwindcss/preflight.css'; }".to_owned(),
            "npm:tailwindcss".to_owned(),
        ));
    }
    let embedded = match base.strip_prefix("npm:") {
        Some(importer) if id.starts_with('.') => Some(npm::resolve_from(importer, id)?),
        _ if !id.starts_with(['.', '/']) && npm::contains_package(id) => {
            Some(npm::resolve(id).or_else(|_| npm::resolve(&format!("{id}.css")))?)
        }
        _ => None,
    };
    if let Some(path) = embedded {
        return Ok((npm::read_text(&path)?.to_owned(), format!("npm:{path}")));
    }
    let path = Path::new(base).join(id);
    let css = std::fs::read_to_string(&path)
        .with_context(|| format!("@import {id:?}: cannot read {}", path.display()))?;
    let dir = path.parent().context("a file has a parent")?;
    Ok((css, dir.to_string_lossy().into_owned()))
}

/// Puts a token in place of each relative `url()`, and its `data:` URL in `inlined`. Tailwind then
/// does not have to read through the data.
fn inline_urls(css: &str, base: &str, inlined: &Mutex<Vec<String>>) -> Result<String> {
    static URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"url\(\s*(?:"([^"]*)"|'([^']*)'|([^"')\s]*))\s*\)"#).unwrap()
    });
    // Every browser that runs the output reads WOFF2, the only format in the binary.
    static WOFF: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#",\s*url\([^)]*\.woff\)\s*format\('woff'\)"#).unwrap());

    let embedded = base.strip_prefix("npm:");
    let css = if embedded.is_some() { WOFF.replace_all(css, "") } else { css.into() };
    let mut failure = None;
    let out = URL.replace_all(&css, |c: &Captures| {
        let url = c.get(1).or(c.get(2)).or(c.get(3)).map_or("", |m| m.as_str());
        let external = url.is_empty() || url.starts_with(['/', '#']) || url.contains(':');
        if external {
            return c[0].to_owned();
        }
        let path = url.split(['?', '#']).next().unwrap_or(url);
        let content = match embedded {
            Some(importer) => {
                npm::resolve_from(importer, &format!("./{}", path.trim_start_matches("./")))
                    .and_then(|path| {
                        Ok(npm::read(&path).context("it is not in the binary")?.to_vec())
                    })
            }
            None => std::fs::read(Path::new(base).join(path)).map_err(Into::into),
        };
        match content {
            Ok(content) => {
                let mut inlined = inlined.lock().unwrap();
                inlined.push(assets::data_url(path, &content));
                format!("url(animotion-file-{})", inlined.len() - 1)
            }
            Err(error) => {
                failure.get_or_insert(error.context(format!("url({url}) in {base}")));
                String::new()
            }
        }
    });
    match failure {
        Some(error) => Err(error),
        None => Ok(out.into_owned()),
    }
}

/// The browsers that Tailwind 4 supports.
fn targets() -> Targets {
    let version = |major: u32, minor: u32| Some(major << 16 | minor << 8);
    Targets::from(Browsers {
        chrome: version(111, 0),
        edge: version(111, 0),
        firefox: version(128, 0),
        safari: version(16, 4),
        ios_saf: version(16, 4),
        ..Browsers::default()
    })
}

fn split(css: &str, target: Target, minify: bool) -> Result<Stylesheets> {
    // The CSS is generated, so a position in it would not help anyone.
    let options = ParserOptions { error_recovery: true, ..ParserOptions::default() };
    let mut sheet = StyleSheet::parse(css, options).map_err(|e| anyhow!("CSS: {}", e.kind))?;
    if target == Target::Page {
        return Ok(Stylesheets { shadow: print(sheet, minify)?, ..Stylesheets::default() });
    }

    let mut document = Vec::new();
    let mut transitions = Vec::new();
    take_document_rules(&mut sheet.rules, &mut document, &mut transitions);
    let Ok(()) = sheet.visit(&mut ForShadowRoot);

    let print_rules = |rules| {
        print(
            StyleSheet::new(vec![String::new()], CssRuleList(rules), ParserOptions::default()),
            minify,
        )
    };
    Ok(Stylesheets {
        document: print_rules(document)?,
        transitions: print_rules(transitions)?,
        shadow: print(sheet, minify)?,
    })
}

fn print(mut sheet: StyleSheet<'_>, minify: bool) -> Result<String> {
    let targets = targets();
    sheet
        .minify(MinifyOptions { targets, ..MinifyOptions::default() })
        .map_err(|e| anyhow!("CSS: {}", e.kind))?;
    let css = sheet
        .to_css(PrinterOptions { minify, targets, ..PrinterOptions::default() })
        .map_err(|e| anyhow!("CSS: {}", e.kind))?;
    Ok(css.code)
}

/// Moves out the rules that do nothing in a shadow root.
fn take_document_rules<'i>(
    rules: &mut CssRuleList<'i>,
    document: &mut Vec<CssRule<'i>>,
    transitions: &mut Vec<CssRule<'i>>,
) {
    rules.0.retain_mut(|rule| match rule {
        CssRule::FontFace(_) | CssRule::Property(_) => {
            document.push(rule.clone());
            false
        }
        // For elements in here, and for `::view-transition-*` out there.
        CssRule::Keyframes(_) => {
            transitions.push(rule.clone());
            true
        }
        CssRule::Style(style) => {
            let selectors =
                style.selectors.to_css_string(PrinterOptions::default()).unwrap_or_default();
            let names_root = selectors == "html"
                && style
                    .declarations
                    .iter()
                    .any(|(p, _)| p.property_id().name() == "view-transition-name");
            if !selectors.contains("::view-transition") && !names_root {
                return true;
            }
            transitions.push(rule.clone());
            // `:root, ::view-transition { … }` is still for in here too.
            selectors.contains(":root")
        }
        CssRule::LayerBlock(block) => {
            take_document_rules(&mut block.rules, document, transitions);
            true
        }
        CssRule::Media(media) => {
            take_document_rules(&mut media.rules, document, transitions);
            true
        }
        CssRule::Supports(supports) => {
            take_document_rules(&mut supports.rules, document, transitions);
            true
        }
        _ => true,
    });
    // The page's root is not the deck's.
    for rule in transitions {
        if let CssRule::Style(style) = rule {
            style.selectors.0.retain(|s| !is_root_only(s));
        }
    }
}

fn is_root_only(selector: &Selector<'_>) -> bool {
    selector.iter_raw_match_order().all(|c| matches!(c, Component::Root))
}

/// Makes a stylesheet mean the same in a shadow root as on a page.
struct ForShadowRoot;

impl<'i> Visitor<'i> for ForShadowRoot {
    type Error = Infallible;

    fn visit_types(&self) -> VisitTypes {
        visit_types!(SELECTORS | LENGTHS)
    }

    fn visit_selector(&mut self, selector: &mut Selector<'i>) -> Result<(), Infallible> {
        for component in selector.iter_mut_raw_match_order() {
            let is_page = match component {
                Component::Root => true,
                Component::LocalName(name) => matches!(&*name.lower_name.0, "html" | "body"),
                _ => false,
            };
            if is_page {
                *component = Component::Host(None);
            }
        }
        Ok(())
    }

    /// `rem` follows the site's root font size, and a deck should not.
    fn visit_length(&mut self, length: &mut LengthValue) -> Result<(), Infallible> {
        if let LengthValue::Rem(rem) = *length {
            *length = LengthValue::Px(rem * 16.0);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn component(css: &str) -> Stylesheets {
        split(css, Target::Component, true).unwrap()
    }

    #[test]
    fn a_page_keeps_everything() {
        let css =
            split(":root{--a:1rem}@property --b{syntax:\"*\";inherits:false}", Target::Page, true)
                .unwrap();
        assert!(css.shadow.contains(":root{--a:1rem}") && css.shadow.contains("@property"));
        assert!(css.document.is_empty() && css.transitions.is_empty());
    }

    #[test]
    fn root_styles_go_to_the_host() {
        let css = component(":root{--spacing:.25rem}html{color:red}body p{margin:2rem}");
        assert_eq!(css.shadow, ":host{--spacing:4px}:host{color:red}:host p{margin:32px}");
    }

    #[test]
    fn fonts_and_properties_go_to_the_document() {
        let css = component(
            "@layer a{@font-face{font-family:F;src:url(f)}p{color:red}}@property --b{syntax:\"*\";inherits:false}",
        );
        assert!(css.document.contains("@font-face") && css.document.contains("@property --b"));
        assert_eq!(css.shadow, "@layer a{p{color:red}}");
    }

    #[test]
    fn view_transitions_go_to_the_document() {
        let css = component(
            ":root,::view-transition{--ease:ease}::view-transition-group(*){animation-duration:1s}\
             html{view-transition-name:none}@keyframes x{to{opacity:0}}",
        );
        assert!(css.shadow.starts_with(":host"), "{}", css.shadow);
        assert!(css.shadow.contains("@keyframes x"));
        assert!(!css.shadow.contains("view-transition-group"));
        assert!(css.transitions.contains("::view-transition{--ease:ease}"), "{}", css.transitions);
        assert!(css.transitions.contains("html{view-transition-name:none}"));
        assert!(css.transitions.contains("@keyframes x"));
    }
}
