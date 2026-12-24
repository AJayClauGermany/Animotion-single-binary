//! Runs Tailwind's own compiler, which is plain JavaScript, in an embedded QuickJS. Nothing else at
//! build time is JavaScript: the output is what the official tools give, class for class.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::LazyLock;

use anyhow::{Context as _, Result, anyhow};
use regex::Regex;
use rquickjs::prelude::Func;
use rquickjs::{CatchResultExt, Context, Function, Object, Promise, Runtime};

use crate::npm;

/// Gives the content of `@import "id"`, with a `base` that comes back for the imports inside it.
pub type Load<'a> = &'a dyn Fn(&str, &str) -> Result<(String, String)>;

const GLUE: &str = "(async (tailwind, css, candidates, load) => {
    const compiler = await tailwind.compile(css, {
        base: '',
        loadStylesheet: async (id, base) => {
            const [content, next] = load(id, base);
            return { path: id, base: next, content };
        },
        loadModule: async (id) => {
            throw new Error(`cannot load ${id}: JavaScript plugins and configs are not supported`);
        },
    });
    return compiler.build(candidates);
})";

pub fn compile(css: &str, candidates: BTreeSet<String>, load: Load<'_>) -> Result<String> {
    let runtime = Runtime::new()?;
    // Tailwind parses recursively. QuickJS allows 256 KB by default.
    runtime.set_max_stack_size(1024 * 1024);
    let context = Context::full(&runtime)?;

    // An error cannot cross QuickJS as itself, so keep it here.
    let failure = Rc::new(RefCell::new(None));

    // SAFETY: `load` is only called while this function runs. The runtime, which owns the closure,
    // is dropped before it returns.
    let load: Load<'static> = unsafe { std::mem::transmute::<Load<'_>, Load<'static>>(load) };

    context
        .with(|ctx| {
            let run = || -> rquickjs::Result<String> {
                let library: Function = ctx.eval(format!(
                    "(function (exports, module) {{ {}\n }})",
                    npm::read_text("tailwindcss/dist/lib.js").expect("Tailwind is in the binary")
                ))?;
                let module = Object::new(ctx.clone())?;
                module.set("exports", Object::new(ctx.clone())?)?;
                let exports: Object = module.get("exports")?;
                library.call::<_, ()>((exports, module.clone()))?;
                let tailwind: Object = module.get("exports")?;

                let failed = Rc::clone(&failure);
                let load = Func::from(move |id: String, base: String| {
                    load(&id, &base).map(|(content, base)| vec![content, base]).map_err(|error| {
                        *failed.borrow_mut() = Some(error);
                        rquickjs::Error::Unknown
                    })
                });
                let glue: Function = ctx.eval(GLUE)?;
                let result: Promise =
                    glue.call((tailwind, css, Vec::from_iter(candidates), load))?;
                result.finish()
            };
            run().catch(&ctx).map_err(|error| match failure.borrow_mut().take() {
                Some(cause) => cause,
                None => {
                    anyhow!("{}", error.to_string().lines().next().unwrap_or_default().to_owned())
                }
            })
        })
        .context("compiling the CSS")
}

/// Everything in `source` that could be a class. Tailwind drops what is not, so this only has to
/// miss nothing.
pub fn candidates(source: &str, into: &mut BTreeSet<String>) {
    static PLAIN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"[^\s"'`<>{}()\[\]=;,]+"#).unwrap());

    let mut add = |word: &str| {
        // `class:flex={on}`, `{ flex: on }` and a sentence's punctuation.
        let word = word.strip_prefix("class:").unwrap_or(word).trim_end_matches([':', '.', ',']);
        // Tailwind's names start with one of these.
        let start = |c: char| c.is_ascii_alphanumeric() || "-!@*[_".contains(c);
        if word.starts_with(start) && word.len() > 1 {
            into.insert(word.to_owned());
        }
    };
    for word in PLAIN.find_iter(source) {
        add(word.as_str());
    }
    // Again for arbitrary values, `w-[calc(1px+2px)]`, whose brackets hold anything but spaces.
    for (at, _) in source.match_indices(['[', '(']) {
        if let Some(word) = around(source, at) {
            add(word);
        }
    }
}

/// The class that has its first bracket at `at`.
fn around(source: &str, at: usize) -> Option<&str> {
    let ends = |c: char| c.is_whitespace() || "\"'`<>{}=;,".contains(c);
    let head = source[..at].rfind(|c| ends(c) || "()[]".contains(c));
    let start = head.map_or(0, |i| i + source[i..].chars().next().map_or(1, char::len_utf8));
    // A value follows `-`, a variant `:`, and `call(…)` neither.
    if start < at && !source[..at].ends_with(['-', ':', '/']) {
        return None;
    }

    let mut depth = 0_usize;
    for (offset, c) in source[at..].char_indices() {
        match c {
            c if depth == 0 && (ends(c) || matches!(c, ']' | ')')) => {
                return Some(&source[start..at + offset]);
            }
            c if c.is_whitespace() => return None,
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            _ => {}
        }
    }
    (depth == 0).then(|| &source[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(source: &str) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        candidates(source, &mut out);
        out
    }

    #[test]
    fn finds_classes_wherever_they_are() {
        let source = r#"
            <p class="text-4xl hover:underline -mt-2 w-1/2 !p-4 @md:flex">
            <p class={['grid', on && 'gap-4', { hidden: !on }]} class:font-bold={on}>
            <p class="w-[calc(1px+2px)] before:content-['a,b'] [&>p]:mt-4 bg-(--x)/50 [mask-type:luminance]">
            <p class="supports-[display:grid]:grid data-[state=open]:p-1 bg-[url('/a.png')]">
            <script>el.classList.replace("text-6xl", `text-8xl`)</script>"#;
        let found = found(source);
        for class in [
            "text-4xl",
            "hover:underline",
            "-mt-2",
            "w-1/2",
            "!p-4",
            "@md:flex",
            "grid",
            "gap-4",
            "hidden",
            "font-bold",
            "w-[calc(1px+2px)]",
            "before:content-['a,b']",
            "[&>p]:mt-4",
            "bg-(--x)/50",
            "[mask-type:luminance]",
            "supports-[display:grid]:grid",
            "data-[state=open]:p-1",
            "bg-[url('/a.png')]",
            "text-6xl",
            "text-8xl",
        ] {
            assert!(found.contains(class), "{class} is missing from {found:?}");
        }
    }

    #[test]
    fn compiles_with_imports() {
        let load = |id: &str, _: &str| match id {
            "a" => Ok((
                "@theme { --color-brand: red; } @tailwind utilities;".to_owned(),
                "x".to_owned(),
            )),
            _ => Err(anyhow!("no {id}")),
        };
        let classes = BTreeSet::from(["text-brand".to_owned(), "nonsense".to_owned()]);
        let css = compile("@import 'a';", classes.clone(), &load).unwrap();
        assert!(css.contains(".text-brand") && !css.contains("nonsense"), "{css}");

        let error = compile("@import 'b';", classes, &load).unwrap_err();
        assert_eq!(format!("{error:#}"), "compiling the CSS: no b");
    }
}
