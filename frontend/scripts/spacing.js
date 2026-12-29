import { readFile, writeFile } from "node:fs/promises";
import { parse } from "svelte/compiler";
import ts from "typescript";

// Prettier preserves blank lines but doesn't insert them between declarations.
function spaced(source) {
  const file = ts.createSourceFile("source.ts", source, ts.ScriptTarget.Latest);
  const lines = source.split("\n");
  const line = (offset) => file.getLineAndCharacterOfPosition(offset).line;
  const group = (node) =>
    ts.isImportDeclaration(node)
      ? "imports"
      : ts.isVariableStatement(node)
        ? "variables"
        : null;

  file.statements.forEach((node, i) => {
    if (!i) return;
    const prev = file.statements[i - 1];
    if (group(node) && group(node) === group(prev)) return;
    // Keep leading comments attached to the declaration they describe.
    const start =
      ts.getLeadingCommentRanges(source, node.pos)?.[0]?.pos ??
      node.getStart(file);
    const row = line(start);
    if (row === line(prev.end) + 1) lines[row] = "\n" + lines[row];
  });
  return lines.join("\n");
}

const config = ts.readConfigFile("tsconfig.json", ts.sys.readFile);
const files = ts.sys.readDirectory(
  ".",
  [".ts", ".svelte"],
  [],
  config.config.include,
);
for (const path of files) {
  const source = await readFile(path, "utf8");
  let result = source;
  if (path.endsWith(".svelte")) {
    const { instance, module } = parse(source, { modern: true });
    for (const script of [instance, module]
      .filter(Boolean)
      .sort((a, b) => b.start - a.start)) {
      const { start, end } = script.content;
      result =
        result.slice(0, start) +
        spaced(source.slice(start, end)) +
        result.slice(end);
    }
  } else {
    result = spaced(source);
  }
  if (result === source) continue;
  if (process.argv.includes("--check")) {
    console.error(`Missing blank lines in ${path}`);
    process.exitCode = 1;
  } else {
    await writeFile(path, result);
  }
}
