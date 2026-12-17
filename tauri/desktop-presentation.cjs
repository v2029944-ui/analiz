'use strict';
const ts = require('typescript');

// Drop only unreachable function declarations from the canonical classic
// script. Keep its initializers in order and treat every packaged script
// (including the lazily loaded folder controllers) as a consumer.
function prunePresentation(assets, presentation) {
  const options = {allowJs: true, noLib: true, target: ts.ScriptTarget.Latest};
  const host = ts.createCompilerHost(options);
  host.getSourceFile = name => assets.has(name)
    ? ts.createSourceFile(name, String(assets.get(name)), options.target, true, ts.ScriptKind.JS)
    : undefined;
  const files = [...assets.keys()].filter(name => name.endsWith('.js'));
  const program = ts.createProgram(files, options, host);
  const source = program.getSourceFile(presentation);
  const checker = program.getTypeChecker();
  const declarations = new Set(source.statements.filter(node => ts.isFunctionDeclaration(node) && node.name));
  const names = new Map();
  for (const node of declarations) names.set(node.name.text, [...(names.get(node.name.text) || []), node]);
  const reachable = new Set();

  function mark(node) {
    if (!declarations.has(node) || reachable.has(node)) return;
    reachable.add(node);
    ts.forEachChild(node, visit);
  }

  function visit(node) {
    if (ts.isIdentifier(node) && names.has(node.text)) {
      const symbol = ts.isShorthandPropertyAssignment(node.parent)
        ? checker.getShorthandAssignmentValueSymbol(node.parent)
        : checker.getSymbolAtLocation(node);
      for (const declaration of symbol?.declarations || []) mark(declaration);
    }
    // Classic scripts also expose their declarations as global properties.
    if ((ts.isPropertyAccessExpression(node) || ts.isElementAccessExpression(node)) &&
        ts.isIdentifier(node.expression) && ['window', 'globalThis', 'self'].includes(node.expression.text)) {
      const property = ts.isPropertyAccessExpression(node);
      const key = property ? node.name : node.argumentExpression;
      if (property || ts.isStringLiteralLike(key)) {
        for (const declaration of names.get(key.text) || []) mark(declaration);
      }
    }
    ts.forEachChild(node, visit);
  }

  for (const file of program.getSourceFiles()) {
    for (const statement of file.statements) {
      if (!declarations.has(statement)) visit(statement);
    }
  }

  let result = '', offset = 0;
  for (const node of declarations) {
    if (reachable.has(node)) continue;
    result += source.text.slice(offset, node.getStart(source));
    offset = node.end;
  }
  return result + source.text.slice(offset);
}

module.exports = {prunePresentation};
