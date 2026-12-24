//! Edits to Animotion's components, for what they only support as a page of their own.
//!
//! They are small enough to apply to the published source, so an update of the package keeps
//! working, or fails the test below.

use anyhow::{Result, ensure};

const IMPORT: &str = "<script lang=\"ts\">\n\timport ";

const PATCHES: &[(&str, &[(&str, &str)])] = &[
    (
        "@animotion/core/dist/components/presentation.svelte",
        &[
            (
                IMPORT,
                "<script lang=\"ts\">\n\timport { adopt, frame, getHost, revealOptions } from 'animotion-runtime/host.js';\n\timport ",
            ),
            (
                "let deck: RevealApi | undefined;",
                "let deck: RevealApi | undefined;\n\tconst host = getHost();\n\tlet root: HTMLElement;",
            ),
            (
                "deck = new Reveal({ ...defaults, ...options });",
                "deck = new Reveal(root, revealOptions(host, defaults, options));\n\t\tadopt(host, deck);",
            ),
            (
                "document.querySelector('.current-fragment')",
                "root.querySelector('.current-fragment')",
            ),
            (
                "<div class=\"reveal\">",
                "<!-- svelte-ignore a11y_no_noninteractive_tabindex -->\n<div bind:this={root} {...frame(host, options)}>",
            ),
        ],
    ),
    (
        "@animotion/core/dist/components/transition.svelte",
        &[
            (
                "import { browser } from '$app/environment';",
                "import { getHost, startViewTransition } from 'animotion-runtime/host.js';\n\tconst browser = true;",
            ),
            (
                "let el = $state<HTMLDivElement>();",
                "let el = $state<HTMLDivElement>();\n\tconst host = getHost();\n\tconst uid = $props.id();",
            ),
            // Only exists on `https:` and `localhost`.
            ("crypto.randomUUID()", "uid"),
            ("document.startViewTransition(fn);", "startViewTransition(host, fn);"),
        ],
    ),
    (
        "@animotion/core/dist/components/slides.svelte",
        &[
            (
                IMPORT,
                "<script lang=\"ts\">\n\timport { slides as modules } from 'animotion:slides';\n\timport ",
            ),
            (
                "import.meta.glob<{\n\t\t\tdefault: Component;\n\t\t\tcomponent?: Component;\n\t\t\tprops?: any;\n\t\t}>('/src/slides/**/slide.svelte', {\n\t\t\teager: true\n\t\t})",
                "modules",
            ),
        ],
    ),
];

pub fn apply(path: &str, source: &str) -> Result<String> {
    let mut source = source.to_owned();
    for (find, replace) in PATCHES.iter().filter(|(file, _)| *file == path).flat_map(|(_, p)| *p) {
        ensure!(source.matches(find).count() == 1, "{path} no longer has one {find:?}");
        source = source.replace(find, replace);
    }
    Ok(source)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_patch_still_applies() {
        for (path, _) in super::PATCHES {
            super::apply(path, crate::npm::read_text(path).unwrap()).unwrap();
        }
    }
}
