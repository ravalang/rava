/** Retain the complete checked function header, including wrapped defaults and effects. */
export function functionHeader(source) {
  let quote = null;
  let comment = false;
  let depth = 0;
  for (let index = 0; index < source.length; index++) {
    const character = source[index];
    if (comment) {
      if (character === '\n') comment = false;
      continue;
    }
    if (quote !== null) {
      if (character === '\\') index++;
      else if (source.startsWith(quote, index)) {
        index += quote.length - 1;
        quote = null;
      }
      continue;
    }
    if (character === '#') comment = true;
    else if (character === '"') {
      quote = source.startsWith('"""', index) ? '"""' : '"';
      index += quote.length - 1;
    } else if ('([{'.includes(character)) depth++;
    else if (')]}'.includes(character)) depth--;
    else if (character === '=' && depth === 0) return source.slice(0, index + 1).trim();
  }
  throw new Error('The checked function declaration has no body separator.');
}
