const assert = require("node:assert/strict");
const test = require("node:test");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const { register } = require("../extension");
const { contributes } = require("../package.json");

const executable = path.resolve(__dirname, "../../../target/debug/stitchfmt");

/** Store absolute ranges for assertions before VS Code's delta encoding. */
class Builder {
  data = [];

  /** Capture one line of a semantic token. */
  push(...span) { this.data.push(span); }

  /** Expose the recorded token sequence. */
  build() { return this.data; }
}

/** Collect the providers, legend and user messages from one isolated registration. */
function editor(binary = executable) {
  const api = { subscriptions: [], errors: [] };
  const vscode = {
    SemanticTokensLegend: class {
      /** Record the provider's mapping from token indices to editor styles. */
      constructor(types) { this.tokenTypes = types; }
    },
    SemanticTokensBuilder: Builder,
    Range: class {
      /** Keep both endpoints of a replacement. */
      constructor(start, end) { Object.assign(this, { start, end }); }
    },
    TextEdit: { replace: (range, newText) => ({ range, newText }) },
    window: { showErrorMessage: msg => api.errors.push(msg) },
    workspace: {
      /** Verify the provider reads the executable setting declared in the manifest. */
      getConfiguration(section) {
        return {
          /** Check the fallback before substituting the test binary. */
          get(key, fallback) {
            const setting = `${section}.${key}`;
            assert.equal(setting, "stitchfmt.executable");
            assert.equal(fallback, "stitchfmt");
            assert.equal(contributes.configuration.properties[setting].default, fallback);
            return binary;
          },
        };
      },
    },
    languages: {
      /** Capture the formatter for simulated editor requests. */
      registerDocumentFormattingEditProvider(language, provider) {
        assert.equal(language, "askama");
        api.format = provider.provideDocumentFormattingEdits;
        return provider;
      },
      /** Capture the highlighter and the legend passed to the editor. */
      registerDocumentSemanticTokensProvider(language, provider, legend) {
        assert.equal(language, "askama");
        api.highlight = provider.provideDocumentSemanticTokens;
        api.types = legend.tokenTypes;
        return provider;
      },
    },
  };
  register(api, vscode);
  return api;
}

/** Provide the subset of a versioned TextDocument used by the adapter. */
function document(text, file = path.join(__dirname, "unsaved.html")) {
  return {
    version: 1,
    uri: file ? { scheme: "file", fsPath: file } : { scheme: "untitled" },
    getText: () => text,
    /** Model editor positions in UTF-16 code units. */
    positionAt(offset) {
      const lines = text.slice(0, offset).split("\n");
      return { line: lines.length - 1, character: lines.at(-1).length };
    },
  };
}

/** Model cancellation and track whether a request releases its listener. */
function cancellationToken() {
  let listener;
  return {
    isCancellationRequested: false,
    /** Expose the current listener count to check cleanup. */
    get listening() { return listener !== undefined; },
    /** Attach a listener for a single child process. */
    onCancellationRequested(callback) {
      listener = callback;
      return { dispose: () => { listener = undefined; } };
    },
    /** Cancel pending work, including any running CLI process. */
    cancel() {
      this.isCancellationRequested = true;
      listener?.();
    },
  };
}

test("registers both providers with the extension lifetime", () => {
  const api = editor();
  assert.equal(api.subscriptions[0].provideDocumentFormattingEdits, api.format);
  assert.equal(api.subscriptions[1].provideDocumentSemanticTokens, api.highlight);
});

test("replaces the full untitled buffer once and releases the listener", async () => {
  const api = editor();
  const token = cancellationToken();
  const doc = document("😊\n<p>{{name}}</p>", null);
  const [edit] = await api.format(doc, {}, token);
  assert.equal(edit.newText, "😊\n<p>{{ name }}</p>");
  assert.deepEqual(edit.range.start, { line: 0, character: 0 });
  assert.deepEqual(edit.range.end, { line: 1, character: 15 });
  assert.equal(token.listening, false);
  assert.deepEqual(await api.format(document(edit.newText), {}, token), []);
  assert.deepEqual(api.errors, []);
});

test("uses the saved path for settings and the unsaved buffer for content", async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "stitchfmt-editor-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  fs.writeFileSync(path.join(dir, "stitchfmt.toml"), "filter_spacing='spaced'");
  const file = path.join(dir, "form.html");
  fs.writeFileSync(file, "on disk");
  const [edit] = await editor().format(document("{{x|trim}}", file), {}, cancellationToken());
  assert.equal(edit.newText, "{{ x | trim }}");
  assert.equal(fs.readFileSync(file, "utf8"), "on disk");
});

test("reports invalid input at its file and line without returning edits", async () => {
  const api = editor();
  assert.deepEqual(await api.format(document("{% if"), {}, cancellationToken()), []);
  assert.ok(api.errors[0].includes("unsaved.html:1:"));
});

test("reports a missing executable without replacing the document", async () => {
  const api = editor(path.join(__dirname, "missing-binary"));
  assert.deepEqual(await api.format(document("{{x}}"), {}, cancellationToken()), []);
  assert.ok(api.errors[0].includes("missing-binary"));
});

test("discards stale edits and suppresses stale diagnostics", async () => {
  const api = editor();
  for (const text of ["{{name}}", "{% if"]) {
    const doc = document(text);
    const pending = api.format(doc, {}, cancellationToken());
    doc.version++;
    assert.deepEqual(await pending, []);
  }
  assert.deepEqual(api.errors, []);
});

test("cancels a running child and disposes its listener", async () => {
  const api = editor();
  const token = cancellationToken();
  const pending = api.format(document("{{name}}"), {}, token);
  assert.equal(token.listening, true);
  token.cancel();
  assert.deepEqual(await pending, []);
  assert.equal(token.listening, false);
  assert.deepEqual(api.errors, []);
});

test("cancellation before a request skips reading the document", async () => {
  const api = editor();
  const token = cancellationToken();
  token.cancel();
  const doc = { version: 1, getText: () => assert.fail("read cancelled buffer") };
  assert.deepEqual(await api.format(doc, {}, token), []);
  assert.equal(await api.highlight(doc, token), undefined);
});

test("edits during the highlight delay skip the obsolete request", async () => {
  const doc = { version: 1, getText: () => assert.fail("read stale buffer") };
  const pending = editor().highlight(doc, cancellationToken());
  doc.version++;
  assert.equal(await pending, undefined);
});

test("maps UTF-8 bytes to UTF-16 and excludes blank lines and CRLF from tokens", async () => {
  const doc = document("😊{{x}}\r\n{# é\r\n\r\n😊 #}{{y}}");
  const spans = await editor().highlight(doc, cancellationToken());
  assert.deepEqual(spans.map(span => span.slice(0, 3)), [
    [0, 2, 2], [0, 4, 1], [0, 5, 2], [1, 0, 4],
    [3, 0, 5], [3, 5, 2], [3, 7, 1], [3, 8, 2],
  ]);
});

test("maps the CLI categories to the registered semantic token legend", async () => {
  const api = editor();
  const doc = document('{{u.name|trim}} {#x#} {% if f(1, "x")');
  const spans = await api.highlight(doc, cancellationToken());
  assert.deepEqual(spans.map(span => api.types[span[3]]), [
    "operator", "variable", "operator", "property", "operator", "function", "operator",
    "comment", "operator", "keyword", "function", "operator", "number", "operator", "string", "operator",
  ]);
});
