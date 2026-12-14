const assert = require("node:assert/strict");
const fs = require("node:fs");
const vscode = require("vscode");
const { execFileSync } = require("node:child_process");

/** Ask VS Code to route a formatting request through the registered provider. */
function format(doc) {
  return vscode.commands.executeCommand("vscode.executeFormatDocumentProvider", doc.uri, {
    tabSize: 2, insertSpaces: true,
  });
}

/** Apply the returned edit and ensure another format request produces no changes. */
async function checkEdit(doc, edit, expected) {
  const change = new vscode.WorkspaceEdit();
  change.replace(doc.uri, edit.range, edit.newText);
  assert.ok(await vscode.workspace.applyEdit(change));
  assert.equal(doc.getText(), expected);
  assert.equal((await format(doc)).length, 0);
}

/** Check the live providers against the CLI and signal completion to the launcher. */
async function run() {
  const input = "<div><p>😊 {{name|upper}}</p></div>";
  const doc = await vscode.workspace.openTextDocument({ language: "askama", content: input });
  const expected = execFileSync("stitchfmt", ["--stdin"], { input, encoding: "utf8" });
  const edits = await format(doc);
  assert.equal(edits.length, 1);
  assert.equal(edits[0].newText, expected);
  const tokens = await vscode.commands.executeCommand("vscode.provideDocumentSemanticTokens", doc.uri);
  assert.equal(tokens.data[1], input.indexOf("{{"));
  await checkEdit(doc, edits[0], expected);
  if (process.env.STITCHFMT_HOST_RESULT) fs.writeFileSync(process.env.STITCHFMT_HOST_RESULT, "passed");
  console.log("Stitchfmt extension host checks passed");
}

module.exports = { run };
