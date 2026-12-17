'use strict';
const ts = require('typescript');

const views = new Map([
  ['desktop-charts.js', ['defaultHideZeroRankingRows', 'renderSinglePeriodRanking',
    'drawChart', 'metricBarFill', 'drawDepartmentMultiChart']],
  ['desktop-appearance.js', ['METRIC_CAPTIONS', 'UI_SIZES', 'appearancePreferences', 'initTheme']]
]);
const entryFile = 'desktop-entry.js';

// A browser write must never run on a partial SQL snapshot. Check the names
// and the section boundaries independently before selecting declarations.
const browserOnly = new Map([
  ['storage', ['loadData', 'saveSettings', 'storeReports', 'storeAllData']],
  ['import', ['saveImport']],
  ['group-save', ['saveGroup']],
  ['group-move', ['moveWork']],
  ['organization-edit', ['saveOrganizations']],
  ['json-import', ['importGroupFile', 'importBackupFile']],
  ['startup', ['wire', 'main']]
]);

function parse(name, text) {
  const file = ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.JS);
  if (file.parseDiagnostics.length) {
    const error = file.parseDiagnostics[0];
    throw Error(name + ': ' + ts.flattenDiagnosticMessageText(error.messageText, '\n'));
  }
  return file;
}

function checkBootstrap(file) {
  const [strict, ...body] = file.statements;
  const entry = body.pop();
  const fail = () => {throw Error('Original interface bootstrap changed');};
  if (!strict || !ts.isExpressionStatement(strict) || !ts.isStringLiteral(strict.expression) ||
      strict.expression.text !== 'use strict' ||
      body.some(node => !ts.isVariableStatement(node) && !ts.isFunctionDeclaration(node)) ||
      !entry || !ts.isExpressionStatement(entry) || !ts.isBinaryExpression(entry.expression)) fail();
  const {left, operatorToken, right} = entry.expression;
  if (operatorToken.kind !== ts.SyntaxKind.EqualsToken ||
      !ts.isPropertyAccessExpression(left) || left.expression.getText() !== 'window' ||
      left.name.text !== 'appReady' || !ts.isCallExpression(right) ||
      right.expression.getText() !== 'main' || right.arguments.length !== 0) fail();
  return entry;
}

function checkWriters(file) {
  const pending = new Map(browserOnly);
  const blocked = new Set();
  const fail = key => {throw Error('Canonical browser-only controller changed: ' + key);};
  let active;
  for (const node of file.statements) {
    for (const {pos, end} of ts.getLeadingCommentRanges(file.text, node.pos) || []) {
      const marker = /^\/\/ browser-only (begin|end) ([\w-]+)$/.exec(file.text.slice(pos, end));
      if (!marker) continue;
      const [, action, key] = marker;
      if (action === 'begin') {
        if (active || !pending.has(key)) fail(active?.key || key);
        active = {key, names: pending.get(key), count: 0};
      } else {
        if (active?.key !== key || active.count !== active.names.length) fail(active?.key || key);
        pending.delete(key);
        active = null;
      }
    }
    if (active) {
      if (!ts.isFunctionDeclaration(node) || node.name?.text !== active.names[active.count++]) fail(active.key);
      blocked.add(node);
    }
  }
  if (pending.size) fail(pending.keys().next().value);
  return blocked;
}

function declaration(node) {
  if (ts.isFunctionDeclaration(node)) return node.name?.text;
  if (ts.isVariableStatement(node) && node.declarationList.declarations.length === 1) {
    const {name} = node.declarationList.declarations[0];
    if (ts.isIdentifier(name)) return name.text;
  }
}

// Preserve the fail-closed contract even for callers using the unpruned
// presenter. The reachability pass omits these guards from a normal package.
function guard(node) {
  const f = ts.factory;
  const message = f.createStringLiteral('Полная загрузка истории и старые обработчики отключены.');
  const error = f.createNewExpression(f.createIdentifier('Error'), undefined, [message]);
  return f.createFunctionDeclaration(undefined, undefined, node.name.text, undefined, [], undefined,
    f.createBlock([f.createThrowStatement(error)]));
}

function composePresentation(controller, read) {
  const browser = parse('browser-app.js', controller);
  const entry = checkBootstrap(browser);
  const blocked = checkWriters(browser);
  const components = new Map();
  for (const [name, required] of views) {
    for (const node of parse(name, read(name)).statements) {
      const key = declaration(node);
      if (!required.includes(key) || components.has(key)) throw Error('Invalid desktop declaration: ' + name + ' ' + key);
      components.set(key, node);
    }
    for (const key of required) {
      if (!components.has(key)) throw Error('Missing desktop declaration: ' + key);
    }
  }

  const printer = ts.createPrinter({newLine: ts.NewLineKind.LineFeed});
  const output = [];
  const used = new Set();
  for (const node of browser.statements) {
    if (node === entry) continue;
    if (blocked.has(node)) {
      output.push(printer.printNode(ts.EmitHint.Unspecified, guard(node), browser));
      continue;
    }
    const key = declaration(node);
    if (components.has(key)) {
      const component = components.get(key);
      if (used.has(key) || node.kind !== component.kind) throw Error('Incompatible desktop declaration: ' + key);
      used.add(key);
      output.push(component.getText());
    } else {
      output.push(node.getText());
    }
  }
  for (const key of components.keys()) {
    if (!used.has(key)) throw Error('Missing browser declaration: ' + key);
  }
  output.push(parse(entryFile, read(entryFile)).text);
  return output.join('\n');
}

module.exports = {composePresentation, presentationFiles: [...views.keys(), entryFile]};
