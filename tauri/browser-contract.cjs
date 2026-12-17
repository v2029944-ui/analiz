'use strict';

const browserAssets = {styles: 'browser.css', xlsx: 'browser-xlsx.js', app: 'browser-app.js'};

// The legacy page remains a tested input. These checks detect changes to its
// chart contract, but never use a snippet as the target of a source rewrite.
function requireUnique(input, token) {
  const count = input.split(token).length - 1;
  if (count !== 1) throw Error('Browser source (expected 1, found ' + count + '): ' + token);
}

function checkBrowserSource(html, script) {
  requireUnique(html, '<div class="chart-view-controls">');
  requireUnique(html, 'id="groupEditor"');
  requireUnique(script, "x:left-9,y:y+4,'text-anchor'");
  for (const anchor of [
    'const restoreSeriesFocus=root.contains',
    'data.filter(Boolean).flatMap(m=>',
    'chartPointNotice(data[i],shown,metric,options,i)',
    'shown=horizontal?periods.slice(start,start+pageSize):periods',
    'periods.length*Math.max(84,bar?series.length*16:0)',
    'const step=usableW/periods.length,px=i=>left+step*(i+.5);\n  const svg=svgEl'
  ]) {
    if (!script.includes(anchor)) throw Error('Chart pagination source changed: ' + anchor);
  }
  const assets = Array.from(html.matchAll(/<(?:link|script)\b[^>]*?\b(?:src|href)="([^"]+)"/g), m => m[1]);
  const expected = Object.values(browserAssets).map(name => 'tauri/' + name);
  if (assets.length !== expected.length || expected.some((name, i) => assets[i] !== name)) {
    throw Error('Browser entry must reference the local stylesheet, XLSX reader and app, in order.');
  }
}

module.exports = {browserAssets, checkBrowserSource};
