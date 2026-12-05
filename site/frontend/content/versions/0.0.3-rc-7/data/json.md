# JSON in Rava

Rava treats JSON as a typed structured value with exact literals, typed interpolation, explicit parsing, and deterministic rendering.

## Construct a document

```rava
def main() ret String =
  let name be "Lina"
  let age be 42
  let document be json"""{"name": ${name}, "age": ${age}}"""
  return call render json(value: document)
```

The program returns `{"name":"Lina","age":42}`. A literal produces a Json value. `${name}` inserts an already-bound value into a complete JSON value position. Supported hole types are Json, String, Int, Bool and FiniteDecimal. Strings are encoded as content, including embedded quotes, control characters and interpolation-looking text.

Source templates use `$$` for a literal dollar. Keys and quoted string fragments remain JSON literal syntax. The compiler diagnoses malformed bodies and unsupported holes at their original source positions. External strings passed to `parse json` use ordinary JSON syntax, with dollar signs retained as data.

## Keep decimal values exact

```rava
def main() ret Outcome of String because JsonIssue =
  let amount be call finite decimal(value: 0.1 + 0.2)?
  let document be json"""{"amount": ${amount}}"""
  let rendered be call render json(value: document)
  return perfect with rendered
```

This returns `perfect("{\"amount\":0.3}")`. A Number enters a hole through the explicit finite-decimal conversion. A rational with a non-terminating decimal expansion returns JsonIssue.NonTerminatingNumber. Exact integer and decimal parsing preserve values beyond machine-number precision.

## Parse external input

```rava
def main() ret Outcome of String because JsonIssue =
  let source be "{\"b\":2,\"a\":1}"
  let document be call parse json(from: source)?
  let rendered be call render canonical json(value: document)
  return perfect with rendered
```

External parsing returns an Outcome. JsonIssue contains NonTerminatingNumber, MalformedSyntax, DuplicateKey and UnsupportedValue. Duplicate keys are compared after escape decoding; `"a"` and `"\u0061"` identify the same key.

## Rendering and equality

`render json(value: document)` emits compact JSON in object insertion order. `render canonical json(value: document)` recursively sorts object keys by Unicode scalar sequence. Both preserve array order and emit exact finite decimals, trimming redundant fractional zeros and normalizing numerical negative zero. Large values use a lowercase exponent spelling when expanded decimal notation would exceed the numeric-token limit; the spelling remains within the same parser profile.

Object equality compares keys and values independently of insertion order. Array equality retains element order. Json values are immutable and have private storage. Persist rendered content through `encode utf8` and the existing FileWrite operations; persistence continues to return its WriteReceipt.

## Resource bounds

The initial format profile bounds input and rendered output to one MiB each, container nesting to 128, nodes to 16,384, numeric spelling to 4,096 characters and absolute decimal exponent to 4,096. Parser scratch has a 64 MiB ceiling and is also bounded by available execution memory for external parsing. Rendering reserves its actual encoded length. Runtime heap, value and traversal budgets also apply. Oversized input and construction use the corresponding compiler/runtime limit errors.
