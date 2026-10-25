# L11 · Text

A name, a message and a report all contain text. Rava gives you `String` for a
sequence of characters and `Text` for a document whose language, structure and
provenance can travel with its content.

## Write and join strings

Double quotes mark a String. `+` joins two Strings exactly: spaces and punctuation
come from the pieces you supply. `${name}` inserts a value into a string. A whole
number, exact number or Bool uses its ordinary written form.

<!-- example: examples/learn/11-text/strings.rava -->

The two results are `Hello, Ana.` and `Ana ordered 3 coffees.` A String plus a number
is a type error: use interpolation when a message includes a number. Compute larger
expressions in a named value before inserting them.

## Write several lines

Triple quotes open a multiline String. Start the content on the next line and put
the closing triple quotes on a line of their own.

<!-- example: examples/learn/11-text/multiline.rava -->

The indentation of the closing quotes is removed from each content line. The blank
line after the heading stays. There is no final line break unless you add an empty
content line before the closing quotes. Use spaces for the indentation margin.
The corresponding `text` prefix produces a multiline Text document.

Ordinary escapes still work: `\n` means a line break, `\t` means a tab and `\\`
means one backslash. Interpolation works in both single-line and multiline strings.

## Keep a dollar template unchanged

Sometimes `${name}` belongs to another template language, such as a Pattern
replacement. The `literal` prefix disables interpolation while keeping ordinary
escapes. It produces the same String type.

<!-- example: examples/learn/11-text/literal.rava -->

The first result uses Ana's name. The second keeps the characters `${name}`. The
third contains a line break because `\n` remains an escape. `literal` can also
prefix triple quotes. Inside an interpolated string, `$$` writes one dollar sign.

## Join documents

`text"Hello"` produces Text. Joining Text with `+` preserves each piece's metadata
and joins its content without adding a space or paragraph break. For a collected
list, admit `Rava.Text` in the manifest and call `join text` once:

<!-- example: examples/learn/11-text/joining/rava.toml -->

This produces the single paragraph `Hello, Ana.` Each original piece remains inside
the joined document. Use the bulk operation for a growing collection; repeatedly
adding to an accumulated Text repeats validation and creates nested joins. Existing
Text size, node and depth limits still apply.

Strings, Text and checked markup remain distinct types. Explicit conversions let
you choose whether to keep document structure or work only with characters. The
[markup guide](/docs/latest/guides/markup/) explains joining Markdown, Html and Ui.

## Try it

Change the name and number in the first program. Add a trailing empty line to the
multiline example. Then replace `literal` with an ordinary string and compare what
happens to `${name}`. These programs calculate values; printing inside a function
uses the explicit console operations introduced in the effects lessons.
