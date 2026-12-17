'use strict';

// Validate the actual shell included in the distribution, before replacing web/.
// Decorative portals can disappear without preventing the application from loading.
function checkWorkspaceHosts(html) {
  const hosts = new Map();
  const pages = new Map();
  const tags = html.matchAll(/<!--[\s\S]*?-->|<([a-z][\w-]*)\b(?:[^>"']|"[^"]*"|'[^']*')*>/gi);
  for (const [tag, name] of tags) {
    if (!name) continue;
    for (const [, attribute, , value] of tag.matchAll(/\s(id|data-page)\s*=\s*(["'])([^"']+)\2/g)) {
      const map = attribute === 'id' ? hosts : pages;
      const entries = map.get(value) || [];
      entries.push(name);
      map.set(value, entries);
    }
  }
  function requireOne(map, key, tag) {
    const entries = map.get(key);
    if (entries?.length !== 1 || (tag && entries[0] !== tag)) {
      throw Error('Отсутствует, повторяется или неверно задан элемент интерфейса ' + key);
    }
  }
  for (const id of ['s1', 's2', 'sharedHeader', 'headerTools', 'toolsPage', 'toolsHeader',
    'desktopNavigation', 'railAnalytics', 'railManagement', 'analyticsTabs', 'managementTabs',
    'navigationPlace', 'divisionChart', 'styleChoices']) requireOne(hosts, id);
  requireOne(hosts, 'appearancePreset', 'input');
  requireOne(hosts, 'refSettings', 'button');
  for (const key of ['s1', 's2', 'chartPanel', 'structurePanel', 'comparison', 'usualPanel',
    'regularityPanel', 'upload', 'groups', 'databases', 'storage']) requireOne(pages, key, 'button');
}

module.exports = {checkWorkspaceHosts};
