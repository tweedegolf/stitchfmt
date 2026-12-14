// The CLI distinguishes delimiters and filters. VS Code styles them as operators and functions.
const types = {
  keyword: "keyword", variable: "variable", string: "string", number: "number",
  filter: "function", operator: "operator", comment: "comment", delimiter: "operator",
  function: "function", property: "property",
};
const tokenTypes = [...new Set(Object.values(types))];

/** Split multiline spans into nonempty UTF-16 ranges, excluding CRLF terminators. */
function pushLines(builder, document, offset, value, type) {
  for (const line of value.split("\n")) {
    const length = line.endsWith("\r") ? line.length - 1 : line.length;
    if (length) {
      const pos = document.positionAt(offset);
      builder.push(pos.line, pos.character, length, type, 0);
    }
    offset += line.length + 1;
  }
}

/** Decode the CLI's ordered, disjoint byte ranges in one pass over the UTF-8 bytes. */
function semanticTokens(builder, document, source, spans) {
  const bytes = Buffer.from(source);
  let byte = 0;
  let offset = 0;
  for (const { start, end, kind } of spans) {
    offset += bytes.toString("utf8", byte, start).length;
    const value = bytes.toString("utf8", start, end);
    pushLines(builder, document, offset, value, tokenTypes.indexOf(types[kind]));
    offset += value.length;
    byte = end;
  }
  return builder.build();
}

module.exports = { tokenTypes, semanticTokens };
