const paths = {
  check: 'M5 12l4 4L19 6',
  s1: 'M3 4h7v6H3z M14 4h7v10h-7z M3 14h7v6H3z M14 18h7v2h-7z',
  s2: 'M3 17l6-6 4 4 8-10 M15 5h6v6 M3 21h18',
  chartPanel: 'M3 3v17h18 M6 14l4-6 4 4 6-8',
  structurePanel: 'M9 3a9 9 0 1 0 12 12H9z M13 2v9h9a9 9 0 0 0-9-9Z',
  comparison: 'M3 6h14m0 0-3-3m3 3-3 3 M21 18H7m0 0 3-3m-3 3 3 3 M3 10v8 M21 6v8',
  usualPanel: 'M2 12h5l3-9 4 18 3-9h5',
  regularityPanel: 'M4 19v-5 M9 19V5 M14 19V9 M19 19V3',
  upload: 'M5 3h10l4 4v14H5z M14 3v5h5 M9 12h6 M9 16h4',
  groups: 'M3 6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z M3 10h18',
  databases: 'M4 5.5a8 3.5 0 1 0 16 0 8 3.5 0 1 0-16 0 M4 5.5v13a8 3.5 0 0 0 16 0v-13 M4 12a8 3.5 0 0 0 16 0',
  storage: 'M3 7h4m4 0h10M3 17h10m4 0h4M7 7a2 2 0 1 0 4 0 2 2 0 1 0-4 0M13 17a2 2 0 1 0 4 0 2 2 0 1 0-4 0',
  panel: 'M4 3.5h16a1 1 0 0 1 1 1v15a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-15a1 1 0 0 1 1-1Z M9 4v16',
  amount: 'M18 5H7l6 7-6 7h11',
  count: 'M5 9h15M4 15h15 M11 4 7 20M17 4l-4 16',
  average: 'M4 12h16 M11 6a1 1 0 1 0 2 0 1 1 0 1 0-2 0 M11 18a1 1 0 1 0 2 0 1 1 0 1 0-2 0',
  calendar: 'M5 5h14a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2 M3 10h18M8 3v4m8-4v4 M8 14h1m3 0h1m3 0h1M8 17h1m3 0h1',
  print: 'M7 9V3h10v6 M7 17H3V9h18v8h-4 M7 14h10v7H7z M17 11.5h1',
  download: 'M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4',
} as const;

export function Icon({name}: {name: keyof typeof paths}) {
  return <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor"
    strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" focusable="false">
    <path d={paths[name]} />
  </svg>;
}
