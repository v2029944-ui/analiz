// Installed by the smoke test on the visible pager button before a Playwright click.
(button, {index, firstDate}) => {
  window.reportPagingSample = null;
  button.addEventListener('click', () => {
    const start = performance.now();
    const pager = button.closest('nav');
    const reports = document.querySelector('#reports');
    let active = window.tauriOperations.reads + window.tauriOperations.saves;
    let ipcCount = 0, queryStart, queryEnd;
    function operation({detail}) {
      const count = detail.reads + detail.saves;
      if (count > active) ipcCount++;
      if (detail.command === 'unified_report_window') {
        if (count > active) queryStart = performance.now();
        if (count < active) queryEnd = performance.now();
      }
      active = count;
    }
    window.addEventListener('tauri-operation-change', operation);
    const observer = new MutationObserver(() => {
      const row = reports.querySelector('tbody tr.report-record');
      if (pager.dataset.sqlWindow !== String(index) || row?.dataset.start !== firstDate) return;
      observer.disconnect();
      // Two frames give WebView2 a paint opportunity after mounting the expected rows.
      requestAnimationFrame(() => requestAnimationFrame(() => {
        const end = performance.now();
        window.removeEventListener('tauri-operation-change', operation);
        if (!row.isConnected || !row.getClientRects().length || queryEnd == null || queryStart == null) {
          window.reportPagingSample = {error: 'Expected mounted report and completed report-window IPC'};
          return;
        }
        window.reportPagingSample = {
          page: index + 1, first_date: firstDate, ipc_count: ipcCount, sql_ipc_ms: queryEnd - queryStart,
          render_ms: end - queryEnd, click_to_rows_ms: end - start
        };
      }));
    });
    observer.observe(reports, {childList: true, subtree: true});
  }, {capture: true, once: true});
}
