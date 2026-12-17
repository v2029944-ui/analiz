'use strict';

// Keep the browser's self-contained stylesheet. For the WebView, give each
// embedded font its own asset and derive the swatches from the chart tokens.
function desktopStyles(source) {
  const fonts = new Map();
  const css = source.replace(/data:font\/woff2;base64,([A-Za-z0-9+/=]+)/g, (_, base64) => {
    const font = Buffer.from(base64, 'base64');
    if (font.toString('ascii', 0, 4) !== 'wOF2') throw Error('Invalid embedded WOFF2 font');
    const file = 'assets/fonts/embedded-' + (fonts.size + 1) + '.woff2';
    fonts.set(file, font);
    return file;
  });
  const rules = [];
  for (const [, palette, theme, tokens] of source.matchAll(/:root\[data-palette="([^"]+)"\]\[data-theme="([^"]+)"\]\{([^}]+)\}/g)) {
    const colors = [0, 1, 2].map(index => {
      const match = tokens.match(new RegExp('--plot-' + index + ':(#[0-9a-f]+);', 'i'));
      if (!match) throw Error('Missing chart color in palette ' + palette);
      return '--sample-' + index + ':' + match[1];
    });
    rules.push('html[data-theme="' + theme + '"] .palette-colors[data-sample="' + palette + '"]{' + colors.join(';') + '}');
  }
  return {css, fonts, paletteCss: rules.join('\n')};
}

module.exports = {desktopStyles};
