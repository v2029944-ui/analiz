'use strict';
const fs = require('node:fs');
const path = require('node:path');
const {browserAssets, checkBrowserSource} = require('./browser-contract.cjs');
const {composePresentation} = require('./desktop-compiler.cjs');
const {renderDesktop} = require('./desktop-templates.cjs');
const {desktopStyles} = require('./desktop-styles.cjs');
const {checkWorkspaceHosts} = require('./workspace-contract.cjs');

const withWorkspace = process.env.ANALIZ_WORKSPACE !== '0';
const referenceStyles = [
  'reference-shell', 'reference-detail', 'figma-shell', 'figma-filters', 'figma-analytics',
  'figma-reports', 'figma-groups', 'figma-database', 'figma-settings', 'figma-management',
  ...(withWorkspace ? ['workspace', 'workspace-styles'] : ['basic-navigation']), 'report-picker', 'managed-reports', 'managed-insights', 'managed-output'
];
const headScripts = ['shared-workspace', 'bridge'];
const bodyScripts = [
  'unified-original', 'unified-horizontal-bars', 'native-errors', 'native-period-selection',
  'app-status', 'analysis-summary', 'unified-base', 'sql-row-scroll', 'unified-coverage',
  'unified-confirmation', 'unified-management', 'database-backups', 'unified-reports',
  'native-metric-kinds', 'period-dynamics', 'unified-extended', 'unified-analytics',
  'reference-calendar', 'reference-detail', 'reference-results', 'reference-filters',
  ...(withWorkspace ? ['workspace'] : []), 'report-presets', 'report-editor',
  'managed-elements', 'managed-presets', 'managed-projection', 'managed-insights', 'managed-print', 'managed-output',
  'managed-summary', 'managed-definitions', 'managed-excel',
  'managed-designer', 'managed-reports', 'report-picker', 'reference-desktop', 'unified-app', 'updates'
];

const read = name => fs.readFileSync(path.join(__dirname, name), 'utf8');
const scriptTag = name => '<script defer src="tauri-' + name + '.js"></script>';
const styleTag = name => '<link rel="stylesheet" href="tauri-' + name + '.css">';

function buildUnified(source, inputs = {}) {
  if (/analiz-unified-sql|tauri-bridge\.js/.test(source)) throw Error('Настольные скрипты уже присутствуют.');
  const controller = (inputs.controller ?? read(browserAssets.app)).replace(/\r\n/g, '\n');
  checkBrowserSource(source, controller);
  const html = renderDesktop(source, read, {
    headScripts: headScripts.map(scriptTag).join('\n'),
    referenceStyles: referenceStyles.map(styleTag).join('\n'),
    bodyScripts: bodyScripts.map(scriptTag).join('\n')
  });
  checkWorkspaceHosts(html);
  const script = composePresentation(controller, read);
  return {html, script, ...desktopStyles(read(browserAssets.styles))};
}

module.exports = {buildUnified, referenceStyles, desktopScripts: [...headScripts, ...bodyScripts]};
