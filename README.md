# animotion, in a single binary

Write [Animotion](https://github.com/animotionjs/animotion) slides, or any Svelte 5 component, and
embed them in a website as a **web component** or an **iframe**. The binary has everything inside:
no Node, Bun, Deno or `node_modules`, and no network access to build.

```svelte
<!-- decks/hello.svelte -->
<script>
	import { Action, Presentation, Slide } from '@animotion/core';
	import { tween } from '@animotion/motion';

	const circle = tween({ x: 100 });
</script>

<Presentation>
	<Slide class="h-full place-content-center place-items-center">
		<svg viewBox="0 0 600 200"><circle cx={circle.x} cy="100" r="50" class="fill-sky-400" /></svg>
		<Action do={() => circle.to({ x: 500 })} undo={() => circle.to({ x: 100 })} />
	</Slide>
</Presentation>
```

```html
<!-- in any page -->
<script type="module" src="/decks/hello.js"></script>
<animotion-hello></animotion-hello>
```

## Install

Download a binary from the releases page once there is a release, or build one with
[Rust](https://rustup.rs) and a C compiler:

```sh
git clone https://github.com/AJayClauGermany/Animotion-single-binary
cargo install --locked --path Animotion-single-binary
```

`cargo install --git` does not work: this repository uses SHA-256 object IDs, which Cargo cannot
fetch. The first build downloads a lot, because the Svelte compiler's repository has a large test corpus.

## Use

```sh
animotion new decks/hello.svelte    # a deck to start from
animotion dev decks                 # preview with live reload, on a page of its own and in an article
animotion build decks -o static/decks
```

`build` writes two files for each `.svelte` file directly in `decks` (components they import can be
in subdirectories). Each is complete by itself; use whichever suits the page:

| File         | Embed it with                                                      |
| ------------ | ------------------------------------------------------------------ |
| `hello.js`   | `<script type="module" src="…">` and `<animotion-hello>`           |
| `hello.html` | `<iframe src="…">`, or open it as a page of its own                |

`--format component` or `--format html` writes only one, and `--watch` keeps building.

### Web component or iframe

The component is part of the page. It lives in a shadow root, so neither the site's CSS nor the
deck's leaks into the other. A deck keeps its 960 × 700 shape at the width it is given, and takes
keys only after a click, so the arrow keys still scroll the article. A component without a
`<Presentation>` inherits the site's font and color, and its attributes are its props:
`<animotion-chart bar-count="5">` sets `barCount` to `'5'`.

The iframe is the fallback, for sites that do not allow scripts in posts, or if something does not
work inside a shadow root.

### Zola

[`examples/zola`](examples/zola) is a complete site. What it takes is
[one shortcode](examples/zola/templates/shortcodes/deck.html), and then in a post:

```
{{ deck(name="binary-search") }}
{{ deck(name="binary-search", as="iframe") }}
```

```sh
cd examples/zola
animotion build decks -o static/decks --watch &
zola serve
```

Other generators work the same way: put the files where static files go.

## What works

- Animotion 1.5: `Presentation`, `Slide`, `Slides`, `Action`, `Transition`, `Code`, `Embed`, `Notes`,
  `tween`, and Reveal's options and auto-animate. `<Slides />` takes `slides/**/slide.svelte` next to
  the deck.
- Svelte 5.62 with runes, TypeScript, `.svelte.js` modules, transitions, motion and stores.
- Tailwind 4: its utilities and arbitrary values, `@theme` and `@utility` in a `.css` file that a
  component imports, and `@apply` there or in a `<style>`.
- Imports of `.js`, `.ts`, `.css` and `.json` files, images and fonts (inlined), and `?raw`.
- Packages by URL: `import confetti from 'https://esm.sh/canvas-confetti@1'`. The reader's browser
  loads these, so they are the one thing not in the output.

## What does not

- Components from before Svelte 5's runes (`export let`, `$:`), and `<style lang="scss">`.
- `import` of npm packages that are not Animotion's own. Use a URL, or copy the file.
- Tailwind plugins and configuration written in JavaScript.
- `<Code lang={…}>` with a value the sources do not spell out somewhere. Name it with `--lang`, and
  a theme with `--theme`. Only the languages and themes a deck uses end up in its output.
- Reveal's math plugin loads KaTeX from a CDN, as it does in Animotion.
- Two different decks on one page each bring their own copy of Svelte and Reveal: about 200 kB
  gzipped for a deck, 15 kB for a component that is not one.

View transitions need a browser with `document.startViewTransition`. The automated tests only run in
Chrome.

## How it works

| Step              | Done by                                                                              |
| ----------------- | ------------------------------------------------------------------------------------ |
| Svelte compiler   | [rsvelte](https://github.com/baseballyama/rsvelte), a port of the official one to Rust |
| Bundling, TypeScript, minifying | [Rolldown](https://rolldown.rs) and [Oxc](https://oxc.rs)              |
| Tailwind          | Tailwind's own compiler, run by [QuickJS](https://bellard.org/quickjs/) inside the binary |
| CSS               | [Lightning CSS](https://lightningcss.dev)                                            |
| Svelte's runtime, Animotion, Reveal, Shiki | the npm packages, compressed into the binary                |

So there is a JavaScript engine inside after all, but only Tailwind runs in it, and there is nothing
to install.

[`src/patches.rs`](src/patches.rs) has the few edits Animotion's components need in a shadow root, and
[`runtime/host.js`](runtime/host.js) explains each.

## Develop

```sh
cargo test                  # the browser tests look for Chrome, or take $CHROME
cargo xtask vendor          # after a change in vendor/packages.toml: download and pack the packages
```

`svelte` in `vendor/packages.toml` has to be the version that rsvelte reproduces; a test compares
them. Pushing a tag such as `v0.1.0` builds and publishes the binaries.

[Boost Software License 1.0](LICENSE). The binary, and what it builds, contain code of the npm
packages above: `animotion licenses` prints their licenses.
