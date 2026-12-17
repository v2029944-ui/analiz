'use strict';
const fs = require('node:fs');
const path = require('node:path');

// VM fixtures expect the entire page in one value. Resolve precisely the
// locally linked inputs, in document order, without evaluating a controller.
function browserSource(html) {
  const read = name => fs.readFileSync(path.resolve(__dirname, '../tauri', name), 'utf8');
  return html
    .replace(/<link rel="stylesheet" href="tauri\/(browser\.css)">/g,
      (_, file) => '<style>' + read(file) + '</style>')
    .replace(/<script src="tauri\/(browser-(?:xlsx|app)\.js)"><\/script>/g,
      (_, file) => '<script>' + read(file) + '</script>');
}

module.exports = {browserSource};
