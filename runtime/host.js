// What animotion's components need to know about where they run: `getHost()` is the custom
// element, or `undefined` on a page of its own.
import { getContext, tick } from 'svelte';
import { transitionCss } from 'animotion:build';

export const HOST = '$$animotion-host';

/** @returns {HTMLElement | undefined} */
export const getHost = () => getContext(HOST);

const PART = 'animotion-';
const ACTIVE = 'data-animotion-transition';

let sheet;
let running = 0;
const named = new Set();

/**
 * `::view-transition-*` rules only work in the document, where they would also restyle the site's
 * own view transitions. So the sheet is only on while one of ours runs.
 */
function toggleSheet(on) {
	if (!sheet) {
		sheet = document.createElement('style');
		sheet.dataset.animotion = 'transitions';
		sheet.textContent = transitionCss;
		document.head.append(sheet);
	}
	sheet.media = on ? 'all' : 'not all';
}

/**
 * Browsers ignore a `view-transition-name` set inside a shadow root: the name has to come from the
 * document. `::part()` rules can give it, so mirror every name as a part.
 */
function exposeNames(host) {
	const elements = [...host.shadowRoot.querySelectorAll('*')];
	// Without its part an element shows its own, current name again.
	for (const { part } of elements) {
		for (const token of [...part]) if (token.startsWith(PART)) part.remove(token);
	}
	const names = elements.map((element) => getComputedStyle(element).viewTransitionName);
	let rules = '';
	names.forEach((name, i) => {
		if (!name || name === 'none') return;
		const part = PART + name;
		elements[i].part.add(part);
		const rule = `${host.localName}[${ACTIVE}]::part(${CSS.escape(part)}){view-transition-name:${CSS.escape(name)}}`;
		if (named.has(rule)) return;
		named.add(rule);
		rules += rule;
	});
	if (rules) sheet.append(rules);
}

/** `document.startViewTransition`, for elements that may be in `host`'s shadow root. */
export function startViewTransition(host, update) {
	if (!host) return document.startViewTransition(update);

	running++;
	toggleSheet(true);
	exposeNames(host);
	host.setAttribute(ACTIVE, '');

	const transition = document.startViewTransition(async () => {
		update();
		await tick();
		exposeNames(host);
	});
	host.animotionTransition = transition;
	transition.finished.finally(() => {
		if (--running === 0) toggleSheet(false);
		if (host.animotionTransition === transition) host.removeAttribute(ACTIVE);
	});
	return transition;
}

/** The `.reveal` element's attributes. An embedded deck keeps its shape and can take focus. */
export function frame(host, { width = 960, height = 700 } = {}) {
	if (!host) return { class: 'reveal' };
	return {
		class: 'reveal animotion-embed',
		style: `aspect-ratio: ${parseFloat(width)} / ${parseFloat(height)}`,
		tabindex: 0
	};
}

const EDITABLE = 'input, textarea, select, [contenteditable]';
const PRESSABLE = 'button, a, summary';

/** Reveal's options, fitted to where the deck runs: Animotion's `defaults`, then the deck's own. */
export function revealOptions(host, defaults, options) {
	// Below this width Reveal replaces the slides with a scrolling page, which cannot work in a box
	// that a site has sized for one slide.
	const boxed = host || window !== window.parent ? { scrollActivationWidth: null } : {};
	// Live reload lands on the slide being edited.
	if (!host) return { ...defaults, ...boxed, hash: __ANIMOTION_DEV__, ...options };

	return {
		...defaults,
		...boxed,
		hideInactiveCursor: false,
		...options,
		embedded: true,
		// The URL belongs to the site.
		hash: false,
		history: false,
		// The site keeps its keys unless the reader is in the deck. Reveal's own `focused` cannot see
		// through a shadow root.
		keyboardCondition: (event) => {
			const active = host.shadowRoot.activeElement;
			if (!active || active.matches(EDITABLE)) return false;
			return !(active.matches(PRESSABLE) && [' ', 'Enter'].includes(event.key));
		}
	};
}

/** Covers what Reveal only does for a deck that is a whole page. */
export function adopt(host, deck) {
	if (!host) return;
	// Reveal puts auto-animate's styles in the document, where they miss a shadow root.
	deck.on('autoanimate', ({ sheet }) => host.shadowRoot.append(sheet));
	// Reveal rescales with the window, but a site can resize the deck alone.
	const observer = new ResizeObserver(() => {
		if (deck.getRevealElement().isConnected) deck.layout();
		else observer.disconnect();
	});
	deck.on('ready', () => observer.observe(host));
}
