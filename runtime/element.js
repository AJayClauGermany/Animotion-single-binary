// Entry of a web component: `<name>.js`.
import { mount, unmount } from 'svelte';
import App from 'animotion:app';
import { HOST } from './host.js';
import { TAG, documentCss, shadowCss } from 'animotion:build';

const sheet = new CSSStyleSheet();
sheet.replaceSync(shadowCss);

// `@font-face` and `@property` do nothing inside a shadow root, so they go in the document.
if (documentCss) {
	const style = document.createElement('style');
	style.dataset.animotion = TAG;
	style.textContent = documentCss;
	document.head.append(style);
}

/** `<x-deck step-count="3">` gives the component the prop `stepCount: '3'`. */
function props(element) {
	const entries = Array.from(element.attributes)
		.filter(({ name }) => !['class', 'id', 'style'].includes(name))
		.map(({ name, value }) => [name.replace(/-(\w)/g, (_, c) => c.toUpperCase()), value]);
	return Object.fromEntries(entries);
}

class AnimotionElement extends HTMLElement {
	#app;

	connectedCallback() {
		if (this.#app) return;
		const root = this.shadowRoot ?? this.attachShadow({ mode: 'open' });
		root.adoptedStyleSheets = [sheet];
		this.#app = mount(App, {
			target: root,
			props: props(this),
			context: new Map([[HOST, this]])
		});
	}

	disconnectedCallback() {
		// Moving an element disconnects and reconnects it. Only unmount one that stays out.
		queueMicrotask(() => {
			if (this.isConnected || !this.#app) return;
			unmount(this.#app);
			this.#app = undefined;
		});
	}
}

if (!customElements.get(TAG)) customElements.define(TAG, AnimotionElement);
