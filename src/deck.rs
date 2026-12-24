//! A deck: one entry component, and what its sources say the build needs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail, ensure};
use regex::Regex;

use crate::npm;

#[derive(Clone, Debug)]
pub struct Deck {
    /// Names the output files, and the element: `<animotion-NAME>`.
    pub name: String,
    pub entry: PathBuf,
}

impl Deck {
    fn new(path: &Path) -> Result<Self> {
        let entry = canonical(path)?;
        let stem =
            entry.file_stem().and_then(|s| s.to_str()).context("a deck needs a UTF-8 name")?;
        let name = kebab(stem);
        ensure!(!name.is_empty(), "{}: the name has no letter or digit", path.display());
        Ok(Self { name, entry })
    }

    pub fn tag(&self) -> String {
        format!("animotion-{}", self.name)
    }

    pub fn dir(&self) -> &Path {
        self.entry.parent().expect("a file has a parent")
    }
}

/// The decks in `inputs`: each `.svelte` file, and each one directly in a directory. Components
/// that a deck imports belong in a subdirectory.
pub fn find(inputs: &[PathBuf]) -> Result<Vec<Deck>> {
    let mut decks = Vec::new();
    for input in inputs {
        if !input.is_dir() {
            ensure!(is_svelte(input), "{} is not a .svelte file", input.display());
            decks.push(Deck::new(input)?);
            continue;
        }
        let mut files: Vec<_> = std::fs::read_dir(input)?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| is_svelte(path) && path.is_file())
            .collect();
        ensure!(!files.is_empty(), "no .svelte file in {}", input.display());
        files.sort();
        for file in files {
            decks.push(Deck::new(&file)?);
        }
    }
    let mut seen = BTreeMap::new();
    for deck in &decks {
        if let Some(other) = seen.insert(&deck.name, &deck.entry) {
            let (a, b) = (other.display(), deck.entry.display());
            bail!("{a} and {b} would both be named {}", deck.name);
        }
    }
    Ok(decks)
}

fn is_svelte(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "svelte")
}

/// An absolute path without Windows' `\\?\` prefix, which would not survive in a module ID.
pub fn canonical(path: &Path) -> Result<PathBuf> {
    let path = path.canonicalize().with_context(|| path.display().to_string())?;
    Ok(match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(plain) => PathBuf::from(plain),
        None => path,
    })
}

/// `BubbleSort` and `bubble_sort` → `bubble-sort`.
fn kebab(name: &str) -> String {
    let mut out = String::new();
    let mut after_lowercase = false;
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            if c.is_ascii_uppercase() && after_lowercase {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        after_lowercase = c.is_ascii_lowercase() || c.is_ascii_digit();
    }
    out.trim_end_matches('-').to_owned()
}

/// Choices the sources do not have to spell out.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    pub langs: Vec<String>,
    pub themes: Vec<String>,
}

/// The deck's own files, and what they use. Everything goes into one output file, so parts that
/// upstream loads on demand (languages, themes, plugins, fonts) are picked before the build.
#[derive(Debug, Default)]
pub struct Sources {
    pub files: BTreeMap<PathBuf, String>,
    /// `slides/<number>/slide.svelte`, for `<Slides />`.
    pub slides: Vec<PathBuf>,
    pub langs: BTreeSet<String>,
    pub themes: BTreeSet<String>,
    pub plugins: BTreeSet<&'static str>,
}

/// The theme of a `<Code>` that names none.
const DEFAULT_THEME: &str = "poimandres";
const REVEAL_PLUGINS: [&str; 4] = ["markdown", "highlight", "math", "notes"];

static IMPORT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\b(?:from|import)\s*\(?\s*['"](\.{1,2}/[^'"]+)['"]"#).unwrap());
static LITERAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"["'`]([a-z0-9][a-z0-9+#.-]*)["'`]"#).unwrap());
static LANG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\blang\s*[=:]\s*|\{lang\}").unwrap());
static LANG_LITERAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\blang\s*[=:]\s*\{?\s*["'`]([^"'`]+)["'`]"#).unwrap());

impl Sources {
    pub fn scan(deck: &Deck, extras: &Extras) -> Result<Self> {
        let mut sources = Self::default();
        sources.visit(&deck.entry)?;
        if sources.mentions("Slides") {
            sources.slides = slides(&deck.dir().join("slides"));
            for slide in sources.slides.clone() {
                sources.visit(&slide)?;
            }
        }

        if sources.mentions("Code") {
            let literals = sources.literals(&LITERAL);
            // `lang={variable}`: the name can be any string in the sources.
            let uses = sources.count(&LANG);
            let named = sources.count(&LANG_LITERAL);
            let langs = if uses > named { &literals } else { &sources.literals(&LANG_LITERAL) };
            sources.langs = known("langs", langs);
            sources.themes = known("themes", &literals);
            sources.themes.insert(DEFAULT_THEME.to_owned());
        }
        for (kind, names, into) in [
            ("langs", &extras.langs, &mut sources.langs),
            ("themes", &extras.themes, &mut sources.themes),
        ] {
            for name in names {
                ensure!(is_known(kind, name), "Shiki has no {name:?} in its {kind}");
                into.insert(name.clone());
            }
        }

        if sources.mentions("plugins") {
            sources.plugins =
                REVEAL_PLUGINS.into_iter().filter(|name| sources.mentions(name)).collect();
        }
        Ok(sources)
    }

    fn visit(&mut self, path: &Path) -> Result<()> {
        if self.files.contains_key(path) {
            return Ok(());
        }
        let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
        let dir = path.parent().expect("a file has a parent");
        // An import that is missing, or is no code, is left for the bundler to deal with.
        let imports: Vec<_> = IMPORT
            .captures_iter(&text)
            .filter_map(|c| {
                ["", ".ts", ".js"]
                    .iter()
                    .map(|x| dir.join(format!("{}{x}", &c[1])))
                    .find(|p| p.is_file())
            })
            .filter(|p| {
                p.extension().is_some_and(|x| ["svelte", "ts", "js", "mjs"].iter().any(|y| x == *y))
            })
            .collect();
        self.files.insert(path.to_owned(), text);
        for import in imports {
            self.visit(&canonical(&import)?)?;
        }
        Ok(())
    }

    /// Whether the word is anywhere in the sources.
    pub fn mentions(&self, word: &str) -> bool {
        let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        self.files.values().any(|text| {
            text.match_indices(word).any(|(at, _)| {
                !is_word(text[..at].chars().next_back())
                    && !is_word(text[at + word.len()..].chars().next())
            })
        })
    }

    pub fn has_char_in(&self, range: std::ops::RangeInclusive<char>) -> bool {
        self.files.values().any(|text| text.chars().any(|c| range.contains(&c)))
    }

    fn count(&self, pattern: &Regex) -> usize {
        self.files.values().map(|text| pattern.find_iter(text).count()).sum()
    }

    fn literals(&self, pattern: &Regex) -> BTreeSet<String> {
        self.files
            .values()
            .flat_map(|t| pattern.captures_iter(t))
            .map(|c| c[1].to_owned())
            .collect()
    }
}

fn slides(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<(u64, PathBuf)> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let number = path.file_name()?.to_str()?.parse().ok()?;
            let slide = path.join("slide.svelte");
            slide.is_file().then_some((number, slide))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

fn is_known(kind: &str, name: &str) -> bool {
    npm::read(&format!("@shikijs/{kind}/dist/{name}.mjs")).is_some() && name != "index"
}

fn known(kind: &str, names: &BTreeSet<String>) -> BTreeSet<String> {
    names.iter().filter(|name| is_known(kind, name)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(source: &str) -> Sources {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deck.svelte");
        std::fs::write(&path, source).unwrap();
        Sources::scan(&Deck::new(&path).unwrap(), &Extras::default()).unwrap()
    }

    #[test]
    fn names_are_kebab_case() {
        for (from, to) in [
            ("deck", "deck"),
            ("BubbleSort", "bubble-sort"),
            ("bubble_sort 2", "bubble-sort-2"),
            ("_draft", "draft"),
            ("HTTPServer", "httpserver"),
        ] {
            assert_eq!(kebab(from), to);
        }
    }

    #[test]
    fn picks_only_the_languages_code_names() {
        let sources = scan(r#"<Code lang="rust" theme="nord" /><circle r="c" class="go" />"#);
        assert_eq!(Vec::from_iter(sources.langs), ["rust"]);
        assert_eq!(Vec::from_iter(sources.themes), ["nord", "poimandres"]);
    }

    #[test]
    fn a_computed_language_can_be_any_literal() {
        let sources = scan(r#"<script>const lang = on ? 'python' : 'ts';</script><Code {lang} />"#);
        assert_eq!(Vec::from_iter(sources.langs), ["python", "ts"]);
    }

    #[test]
    fn no_code_needs_no_languages() {
        let sources = scan(r#"<p class="css">nord</p>"#);
        assert!(sources.langs.is_empty() && sources.themes.is_empty());
    }

    #[test]
    fn plugins_have_to_be_asked_for() {
        assert!(scan("<Presentation>markdown</Presentation>").plugins.is_empty());
        let sources = scan("<Presentation plugins={{ notes: true }} />");
        assert_eq!(Vec::from_iter(sources.plugins), ["notes"]);
    }
}
