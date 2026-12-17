import {useLayoutEffect} from 'react';
import {createRoot, type Root} from 'react-dom/client';
import {createPortal, flushSync} from 'react-dom';
import {Icon} from './icons';
import {Appearance} from './appearance';
import {DivisionChart} from './division-chart';
import type {ChartData} from './chart-model';
import {WorkspaceBoundary} from './error-boundary';
import {diagnostics, missingHost, recordError, rootOptions, setDiagnosticRoute} from './diagnostics';

type Screen = 's1' | 's2';
type Panel = 'chartPanel' | 'structurePanel' | 'comparison' | 'usualPanel' | 'regularityPanel'
  | 'upload' | 'groups' | 'databases' | 'storage';
type Page = Screen | Panel;
interface Navigation {
  links: {key: Page; button: HTMLButtonElement; label: string}[];
  management: Panel[];
  toggle: () => void;
  fallback: () => () => void;
}
type Route = {screen: Screen; panel: Panel | 'changes' | 'overviewPanel' | ''; compact: boolean; reading: boolean};

function host(id: string) {
  const node = document.getElementById(id);
  if (!node) throw new Error('В интерфейсе отсутствует элемент ' + id);
  return node;
}

function readTargets() {
  const targets = {
    preset: host('appearancePreset'), choices: host('styleChoices'),
    amount: document.querySelector('#s1 .metric-card[data-metric=amount]'),
    count: document.querySelector('#s1 .metric-card[data-metric=count]'),
    average: document.querySelector('#s1 .metric-card[data-metric=average]'),
    calendar: document.querySelector('#reportShell .filter-fold > summary'),
    print: document.querySelector('#s1 [data-print-report]'),
    download: document.querySelector('#s1 .data-card .card-heading button'),
  };
  for (const [key, node] of Object.entries(targets)) if (!node) missingHost(key);
  return targets;
}
type Targets = ReturnType<typeof readTargets>;

function SummaryIcons({targets}: {targets: Targets}) {
  const {calendar, print, download} = targets;
  return <>
    {(['amount', 'count', 'average'] as const).map(key => {
      const card = targets[key];
      return card && createPortal(<span className="metric-symbol"><Icon name={key}/></span>, card, key);
    })}
    {calendar && createPortal(<Icon name="calendar"/>, calendar)}
    {print && createPortal(<Icon name="print"/>, print)}
    {download && createPortal(<Icon name="download"/>, download)}
  </>;
}

function NavigationFallback({model}: {model: Navigation}) {
  useLayoutEffect(model.fallback, [model]);
  return null;
}

function Sidebar({model, screen, panel, compact, reading, portals}: Route & {
  model: Navigation; portals: Targets | {error: unknown};
}) {
  if ('error' in portals) throw portals.error;
  const manage = model.management.some(key => key === panel);
  const current = manage || reading ? panel : screen;
  const caption = panel === 'changes' ? 'История соседних периодов'
    : model.links.find(link => link.key === current)?.label;
  const toggle = compact ? 'Развернуть меню' : 'Свернуть меню';
  const {preset, choices} = portals;
  return <>
    <button type="button" className="workspace-icon" title={toggle} aria-label={toggle}
      aria-controls="desktopNavigation" aria-expanded={!compact} onClick={model.toggle}>
      <Icon name="panel" />
    </button>
    <span>{manage ? 'Управление' : 'Аналитика'}</span>
    <strong>{caption}</strong>
    {model.links.map(({key, button, label}) =>
      button.isConnected && createPortal(<><Icon name={key}/><span>{label}</span></>, button, key))}
    {preset instanceof HTMLInputElement && createPortal(<Appearance preset={preset}/>, choices)}
    <SummaryIcons targets={portals}/>
  </>;
}

let chart: Root | undefined;
let view: {update: (screen: Screen, panel: Route['panel'], compact: boolean, reading: boolean) => void} | undefined;
function mount(model: Navigation, initialScreen: Screen, initialPanel: Route['panel']) {
  if (view) return view;
  const navigationHost = host('navigationPlace'), chartHost = host('divisionChart');
  const navigation = createRoot(navigationHost, rootOptions('навигация', WorkspaceBoundary));
  let targets: Targets | undefined;
  function update(screen: Screen, panel: Route['panel'], compact: boolean, reading: boolean) {
    setDiagnosticRoute(screen, panel);
    let portals: Targets | {error: unknown};
    try {
      if (!targets || Object.values(targets).some(node => node && !node.isConnected)) {
        targets = readTargets();
      }
      portals = targets;
    } catch (error) {
      // Keep lookup failures inside the navigation boundary and retry on the next route.
      portals = {error};
    }
    navigation.render(
      <WorkspaceBoundary label="навигация" resetOn={screen + '/' + panel}
        fallback={<NavigationFallback model={model}/>}>
        <Sidebar model={model} portals={portals} screen={screen} panel={panel} compact={compact} reading={reading}/>
      </WorkspaceBoundary>
    );
  }
  try {
    chart = createRoot(chartHost, rootOptions('диаграмма', WorkspaceBoundary));
    // Header measurements and keyboard navigation are installed in this same turn.
    flushSync(() => update(initialScreen, initialPanel, false, false));
    view = {update};
    return view;
  } catch (error) {
    recordError('uncaught', 'навигация', error);
    navigation.unmount();
    chart?.unmount();
    chart = undefined;
    throw error;
  }
}

function showChart(data: ChartData | null) {
  chart?.render(data ?
    <WorkspaceBoundary label="диаграмма" resetOn={data}
      fallback={<p role="status">Не удалось показать диаграмму подразделений.</p>}>
      <DivisionChart key={data.metric} {...data}/>
    </WorkspaceBoundary> : null);
}

declare global {
  interface Window { analizWorkspace?: {mount: typeof mount; showChart: typeof showChart; diagnostics: typeof diagnostics} }
}
window.analizWorkspace = Object.freeze({mount, showChart, diagnostics});
