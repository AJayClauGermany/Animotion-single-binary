// Stands in for `shiki`. The full package loads any of 300 languages on demand. A single file
// cannot, so the build picks the ones that the sources name.
import { codeToTokens, createShikiInternal } from '@shikijs/core';
import { createJavaScriptRegexEngine } from '@shikijs/engine-javascript';
import { langs, themes } from 'animotion:shiki-registry';

const PLAIN = ['text', 'txt', 'plain', 'plaintext', 'ansi'];

function pick(kind, registry, name) {
	if (typeof name !== 'string') return name;
	if (registry[name]) return registry[name];
	throw new Error(
		`animotion: the ${kind} "${name}" is not in this build. ` +
			`Write the name as a plain string in your component, or pass --${kind} ${name}.`
	);
}

export async function createHighlighter(options) {
	const internal = await createShikiInternal({
		engine: createJavaScriptRegexEngine({ forgiving: true }),
		themes: options.themes.map((name) => pick('theme', themes, name)),
		langs: options.langs
			.filter((name) => !PLAIN.includes(name))
			.map((name) => pick('lang', langs, name))
	});
	return { ...internal, codeToTokens: (code, o) => codeToTokens(internal, code, o) };
}
