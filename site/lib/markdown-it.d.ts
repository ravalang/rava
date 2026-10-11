// The part of markdown-it that the site uses. Its type package is not in the local npm cache.
declare module 'markdown-it' {
  export interface Token {
    type: string;
    tag: string;
    info: string;
    content: string;
    attrs: Array<[string, string]> | null;
    children: Token[] | null;
    attrGet(name: string): string | null;
    attrSet(name: string, value: string): void;
  }
  export interface Renderer {
    rules: { [name: string]: ((tokens: Token[], index: number, options: unknown, env: unknown, self: Renderer) => string) | undefined };
    renderToken(tokens: Token[], index: number, options: unknown): string;
  }
  export default class MarkdownIt {
    constructor(options?: { html?: boolean; linkify?: boolean; typographer?: boolean });
    renderer: Renderer;
    render(source: string): string;
    renderInline(source: string): string;
  }
}
