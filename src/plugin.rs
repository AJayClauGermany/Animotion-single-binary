//! The bundler plugin: finds modules in the binary, compiles Svelte, and sets CSS aside for
//! [`crate::css`].

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, anyhow, ensure};
use rolldown::plugin::{
    HookLoadArgs, HookLoadOutput, HookLoadReturn, HookResolveIdArgs, HookResolveIdOutput,
    HookResolveIdReturn, HookUsage, Plugin, PluginContext, SharedLoadPluginContext,
};
use rolldown_common::side_effects::HookSideEffects;
use rolldown_common::{ModuleType, ResolvedExternal};

use crate::deck::{Deck, Sources};
use crate::{assets, npm, patches, svelte};

/// Marks the ID of a module that is not a file on disk. What follows is `<package>/<path>`, or one
/// of the names below.
const EMBEDDED: &str = "\0embedded:";

pub const ENTRY: &str = "animotion:entry";
/// The entry component.
const APP: &str = "animotion:app";
/// The tag and CSS of this build. See [`crate::css::Placeholder`].
const BUILD: &str = "animotion:build";
const SLIDES: &str = "animotion:slides";
const SHIKI_REGISTRY: &str = "animotion:shiki-registry";
const NOTHING: &str = "animotion:nothing";

/// The files of `runtime/`, as a package of their own.
const RUNTIME: &[(&str, &str)] = &[
    ("element.js", include_str!("../runtime/element.js")),
    ("host.js", include_str!("../runtime/host.js")),
    ("page.js", include_str!("../runtime/page.js")),
    ("shiki.js", include_str!("../runtime/shiki.js")),
];
pub const RUNTIME_PACKAGE: &str = "animotion-runtime";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// One HTML file, to open or to frame.
    Page,
    /// One JavaScript module that defines a custom element.
    Component,
}

/// What the plugin gathers besides the modules it returns.
#[derive(Debug, Default)]
pub struct Found {
    /// The CSS of each module that has some, by module ID.
    pub styles: HashMap<String, String>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub struct AnimotionPlugin {
    pub deck: Deck,
    pub sources: Arc<Sources>,
    pub target: Target,
    pub found: Arc<Mutex<Found>>,
}

/// The `<package>/<path>` or virtual name in a module ID.
pub fn embedded(id: &str) -> Option<&str> {
    id.strip_prefix(EMBEDDED)
}

impl Plugin for AnimotionPlugin {
    fn name(&self) -> Cow<'static, str> {
        "animotion".into()
    }

    fn register_hook_usage(&self) -> HookUsage {
        HookUsage::ResolveId | HookUsage::Load
    }

    async fn resolve_id(
        &self,
        _: &PluginContext,
        args: &HookResolveIdArgs<'_>,
    ) -> HookResolveIdReturn {
        self.resolve(args.specifier, args.importer).map_err(|error| self.fail(error))
    }

    async fn load(&self, _: SharedLoadPluginContext, args: &HookLoadArgs<'_>) -> HookLoadReturn {
        let loaded = match embedded(args.id) {
            Some(name) if name.starts_with("animotion:") => self.generate(name).map(js).map(Some),
            Some(path) => self.load_embedded(args.id, path).map(Some),
            None => self.load_file(args.id),
        };
        loaded.map_err(|error| self.fail(error))
    }
}

fn js(code: String) -> HookLoadOutput {
    HookLoadOutput { code: code.into(), module_type: Some(ModuleType::Js), ..Default::default() }
}

impl AnimotionPlugin {
    /// Keeps the message for [`crate::bundle`], which shows it without the bundler's wrapping.
    fn fail(&self, error: anyhow::Error) -> anyhow::Error {
        self.found.lock().unwrap().errors.push(format!("{error:#}"));
        error
    }

    fn resolve(&self, specifier: &str, importer: Option<&str>) -> HookResolveIdReturn {
        let found = |id: String| Ok(Some(HookResolveIdOutput::from_id(id)));

        if specifier == APP {
            return found(
                self.deck.entry.to_str().context("the deck's path is not UTF-8")?.to_owned(),
            );
        }
        if specifier.starts_with("animotion:") {
            return found(format!("{EMBEDDED}{specifier}"));
        }
        // `animotion:slides` imports files.
        if Path::new(specifier).is_absolute() {
            return found(specifier.to_owned());
        }
        // The browser loads these itself.
        if specifier.starts_with("https://") || specifier.starts_with("http://") {
            return Ok(Some(HookResolveIdOutput {
                external: Some(ResolvedExternal::Bool(true)),
                ..HookResolveIdOutput::from_id(specifier)
            }));
        }

        let Some(importer) = importer.and_then(embedded) else {
            if let (Some((path, query)), Some(importer)) = (specifier.split_once('?'), importer)
                && path.starts_with('.')
            {
                let dir = Path::new(importer).parent().context("the importer has no parent")?;
                let path = crate::deck::canonical(&dir.join(path))?;
                return found(format!("{}?{query}", path.to_str().context("a path is not UTF-8")?));
            }
            // A package on disk never replaces an embedded one: the versions belong together.
            return match npm::contains_package(specifier) || specifier == "shiki" {
                true => found(format!("{EMBEDDED}{}", self.resolve_embedded(specifier, None)?)),
                false => Ok(None),
            };
        };
        found(format!("{EMBEDDED}{}", self.resolve_embedded(specifier, Some(importer))?))
    }

    fn resolve_embedded(&self, specifier: &str, importer: Option<&str>) -> Result<String> {
        if specifier == "shiki" {
            return Ok(format!("{RUNTIME_PACKAGE}/shiki.js"));
        }
        if let Some(plugin) = specifier.strip_prefix("reveal.js/plugin/")
            && importer.is_some()
            && !self.sources.plugins.contains(plugin)
        {
            return Ok(NOTHING.to_owned());
        }
        // Only for `codeToHtml`, which nothing here calls.
        if specifier == "hast-util-to-html" {
            return Ok(NOTHING.to_owned());
        }
        if let Some(name) = specifier.strip_prefix("animotion-runtime/").or_else(|| {
            importer?.starts_with(RUNTIME_PACKAGE).then(|| specifier.strip_prefix("./"))?
        }) {
            return Ok(format!("{RUNTIME_PACKAGE}/{name}"));
        }
        match importer {
            Some(importer) if !importer.starts_with("animotion") => {
                npm::resolve_from(importer, specifier)
            }
            _ => npm::resolve(specifier),
        }
    }

    /// The code of a module that depends on the deck.
    fn generate(&self, name: &str) -> Result<String> {
        let mut code = String::new();
        match name {
            ENTRY => {
                let entry = match self.target {
                    Target::Page => "page.js",
                    Target::Component => "element.js",
                };
                writeln!(code, "import '{RUNTIME_PACKAGE}/{entry}';")?;
            }
            BUILD => {
                writeln!(code, "export const TAG = {:?};", self.deck.tag())?;
                for css in crate::css::Placeholder::ALL {
                    writeln!(code, "export const {} = '{}';", css.export(), css.token())?;
                }
            }
            SLIDES => {
                writeln!(code, "export const slides = {{}};")?;
                for (i, slide) in self.sources.slides.iter().enumerate() {
                    let path = slide.to_str().context("a slide's path is not UTF-8")?;
                    let number = slide.parent().and_then(Path::file_name).context("no number")?;
                    let key = format!("slides/{}/slide.svelte", number.to_string_lossy());
                    writeln!(
                        code,
                        "import * as slide{i} from {path:?};\nslides[{key:?}] = slide{i};"
                    )?;
                }
            }
            SHIKI_REGISTRY => {
                for (kind, names) in
                    [("langs", &self.sources.langs), ("themes", &self.sources.themes)]
                {
                    let mut entries = String::new();
                    for (i, name) in names.iter().enumerate() {
                        writeln!(code, "import {kind}{i} from '@shikijs/{kind}/{name}';")?;
                        write!(entries, "{name:?}: {kind}{i}, ")?;
                    }
                    writeln!(code, "export const {kind} = {{ {entries}}};")?;
                }
            }
            NOTHING => code.push_str("export default undefined;\nexport const toHtml = undefined;"),
            _ => return Err(anyhow!("there is no module {name}")),
        }
        Ok(code)
    }

    fn load_embedded(&self, id: &str, path: &str) -> Result<HookLoadOutput> {
        let text = match path.split_once('/') {
            Some((RUNTIME_PACKAGE, name)) => {
                let file = RUNTIME.iter().find(|(file, _)| *file == name);
                file.with_context(|| format!("there is no {path}"))?.1
            }
            _ => npm::read_text(path)?,
        };
        if path.ends_with(".css") {
            return Ok(self.keep_style(id, text.to_owned()));
        }
        let code = if path.ends_with(".svelte") {
            self.compile_svelte(id, path, &patches::apply(path, text)?, false)?
        } else if path.ends_with(".svelte.js") {
            svelte::compile_module(path, text)?
        } else {
            text.to_owned()
        };
        let side_effects = npm::is_side_effect_free(path).then_some(HookSideEffects::False);
        Ok(HookLoadOutput { side_effects, ..js(code) })
    }

    /// A file of the deck, or `None` for what the bundler reads by itself.
    fn load_file(&self, id: &str) -> Result<Option<HookLoadOutput>> {
        let (path, query) = id.split_once('?').map_or((id, None), |(path, q)| (path, Some(q)));
        let read = || std::fs::read_to_string(path).with_context(|| path.to_owned());
        let shown = || self.shown(path);

        if query == Some("raw") {
            return Ok(Some(js(format!("export default {};", serde_json::to_string(&read()?)?))));
        }
        if query == Some("url") || assets::mime(path).is_some() {
            let content = std::fs::read(path).with_context(|| path.to_owned())?;
            return Ok(Some(js(format!("export default {:?};", assets::data_url(path, &content)))));
        }
        ensure!(query.is_none(), "{}: only ?raw and ?url are supported", shown());

        if path.ends_with(".svelte") {
            return Ok(Some(js(self.compile_svelte(id, &shown(), &read()?, true)?)));
        }
        if path.ends_with(".svelte.js") || path.ends_with(".svelte.ts") {
            return Ok(Some(js(svelte::compile_module(&shown(), &read()?)?)));
        }
        if path.ends_with(".css") {
            return Ok(Some(self.keep_style(id, read()?)));
        }
        Ok(None)
    }

    /// A path to show, and to name a component by: the same on every machine.
    fn shown(&self, path: &str) -> String {
        let path = Path::new(path);
        path.strip_prefix(self.deck.dir()).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    fn compile_svelte(&self, id: &str, name: &str, source: &str, warn: bool) -> Result<String> {
        let compiled = svelte::compile(name, source)?;
        let mut found = self.found.lock().unwrap();
        if warn {
            found.warnings.extend(compiled.warnings);
        }
        if let Some(css) = compiled.css {
            found.styles.insert(id.to_owned(), css);
        }
        Ok(compiled.js)
    }

    fn keep_style(&self, id: &str, css: String) -> HookLoadOutput {
        self.found.lock().unwrap().styles.insert(id.to_owned(), css);
        HookLoadOutput {
            // Keeps the module in the graph, which gives the order of the CSS.
            side_effects: Some(HookSideEffects::NoTreeshake),
            ..js(String::new())
        }
    }
}
