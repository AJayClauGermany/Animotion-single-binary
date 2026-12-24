+++
title = "Binary search, one step at a time"
date = 2026-12-24
+++

Looking for a number in a sorted list? Start in the middle, and throw away the half that
cannot have it. Click the deck, then press <kbd>→</kbd>.

{{ deck(name="binary-search") }}

Each step halves what is left, so a million numbers take no more than twenty. Try it yourself.
This one is not a slide deck, just a Svelte component that takes its colors and font from the post:

{{ deck(name="halving") }}

The same deck again, this time in an iframe:

{{ deck(name="binary-search", as="iframe") }}
