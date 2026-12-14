const { execFile } = require("node:child_process");
const { tokenTypes, semanticTokens } = require("./tokens");

const HIGHLIGHT_DELAY_MS = 120;

/** Pass a real buffer's path to the CLI for configuration and diagnostics. */
function argumentsFor(uri, highlight) {
  const args = highlight ? ["--highlight"] : [];
  if (uri.scheme === "file") args.push("--stdin-filepath", uri.fsPath);
  args.push("--stdin");
  return args;
}

/** Pipe the unsaved buffer to the CLI. A cancelled request owns its child process. */
function invoke(executable, args, text, token) {
  return new Promise((resolve, reject) => {
    const options = { maxBuffer: 32 * 1024 * 1024 };
    const child = execFile(executable, args, options, (error, stdout, stderr) => {
      cancellation.dispose();
      if (token.isCancellationRequested) return resolve(undefined);
      if (error) return reject(new Error(stderr.trim() || error.message));
      resolve(stdout);
    });
    const cancellation = token.onCancellationRequested(() => child.kill());
    // On a configuration error the CLI may close stdin before the write finishes.
    child.stdin.on("error", err => { if (err.code !== "EPIPE") reject(err); });
    child.stdin.end(text, "utf8");
  });
}

/** Ignore results and diagnostics for cancelled requests or superseded versions. */
async function request(vscode, document, token, highlight) {
  const version = document.version;
  const stale = () => token.isCancellationRequested || version !== document.version;
  if (stale()) return;
  if (highlight) await new Promise(resolve => setTimeout(resolve, HIGHLIGHT_DELAY_MS));
  if (stale()) return;

  const source = document.getText();
  const executable = vscode.workspace.getConfiguration("stitchfmt").get("executable", "stitchfmt");
  try {
    const output = await invoke(executable, argumentsFor(document.uri, highlight), source, token);
    if (!stale()) return { source, output };
  } catch (error) {
    if (stale()) return;
    if (highlight) throw error;
    vscode.window.showErrorMessage("Stitchfmt: " + error.message);
  }
}

/** Return a single whole-document edit only when formatting changes the buffer. */
async function format(vscode, document, token) {
  const result = await request(vscode, document, token, false);
  if (!result || result.output === result.source) return [];
  const range = new vscode.Range(document.positionAt(0), document.positionAt(result.source.length));
  return [vscode.TextEdit.replace(range, result.output)];
}

/** Convert the CLI's JSON response into semantic tokens for this document. */
async function highlight(vscode, legend, document, token) {
  const result = await request(vscode, document, token, true);
  if (!result) return;
  const builder = new vscode.SemanticTokensBuilder(legend);
  return semanticTokens(builder, document, result.source, JSON.parse(result.output));
}

/** Register both providers against the supplied editor API and track their lifetimes. */
function register(context, vscode) {
  const legend = new vscode.SemanticTokensLegend(tokenTypes);
  context.subscriptions.push(
    vscode.languages.registerDocumentFormattingEditProvider("askama", {
      provideDocumentFormattingEdits: (doc, _options, token) => format(vscode, doc, token),
    }),
    vscode.languages.registerDocumentSemanticTokensProvider("askama", {
      provideDocumentSemanticTokens: (doc, token) => highlight(vscode, legend, doc, token),
    }, legend)
  );
}

/** Load the editor API only when running in the VS Code extension host. */
function activate(context) {
  register(context, require("vscode"));
}

module.exports = { activate, register };
