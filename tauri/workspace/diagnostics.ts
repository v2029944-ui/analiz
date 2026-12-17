import type {RootOptions} from 'react-dom/client';
import type {WorkspaceBoundary} from './error-boundary';

type Label = 'диаграмма' | 'навигация';
type Kind = 'caught' | 'uncaught' | 'recoverable' | 'host';
type Entry = Readonly<{
  time: number; kind: Kind; label: Label; message: string; componentStack: string; route: string;
}>;

const history: Entry[] = [];
const limit = 50;
let next = 0;
let route = '';

export function setDiagnosticRoute(screen: string, panel: string) {
  route = screen + '/' + panel;
}

export function diagnostics() {
  return Object.freeze([...history.slice(next), ...history.slice(0, next)]);
}

function record(kind: Kind, label: Label, message: string, componentStack = '') {
  history[next] = Object.freeze({time: Date.now(), kind, label, message, componentStack, route});
  next = (next + 1) % limit;
}

export function missingHost(key: string) {
  record('host', 'навигация', key);
}

// Error messages can contain file names or report data. Keep only the category
// and component identifiers, never the exception text, JS stack or source URLs.
export function recordError(kind: Exclude<Kind, 'host'>, label: Label, error: unknown, stack?: string | null) {
  const category = error instanceof TypeError ? 'TypeError'
    : error instanceof RangeError ? 'RangeError'
    : error instanceof DOMException ? (error.name === 'NotFoundError' ? 'NotFoundError' : 'DOMException')
    : 'Error';
  const frames = Array.from((stack ?? '').matchAll(/^\s*at ([\w$]+)(?:\s+\(|$)/gm), m => m[1]);
  record(kind, label, category, frames.slice(0, 12).join(' > '));
  console.error('Ошибка интерфейса (' + label + ')', kind, category);
}

export function rootOptions(label: Label, boundary: typeof WorkspaceBoundary): RootOptions {
  return {
    onCaughtError(error, info) {
      // WorkspaceBoundary records its own error in componentDidCatch.
      if (!(info.errorBoundary instanceof boundary)) recordError('caught', label, error, info.componentStack);
    },
    onUncaughtError: (error, info) => recordError('uncaught', label, error, info.componentStack),
    onRecoverableError: (error, info) => recordError('recoverable', label, error, info.componentStack),
  };
}
