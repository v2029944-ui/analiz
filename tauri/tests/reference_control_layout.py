"""Check the geometry of rendered controls, including in the installed WebView2."""

from playwright.sync_api import TimeoutError as PlaywrightTimeoutError


def check_control_layout(page):
    inspect = """() => {
      const errors = [], rect = node => node.getBoundingClientRect();
      const visible = node => node && rect(node).width > 0 && rect(node).height > 0 &&
        getComputedStyle(node).visibility === 'visible';
      const tolerance = 2;
      const titleBox = label => {
        for (const child of label.childNodes) {
          if (!(child.textContent || '').trim() ||
              (child.nodeType !== Node.TEXT_NODE && child.tagName !== 'SPAN')) continue;
          const range = document.createRange();
          range.selectNodeContents(child);
          return range.getClientRects()[0];
        }
      };
      const paint = document.createElement('canvas').getContext('2d');
      const color = value => { paint.fillStyle = value; return paint.fillStyle; };
      const close = (a,b) => Math.abs(a-b) <= tolerance;
      const header = document.querySelector('#sharedHeader');
      const navigation = header?.querySelector('.main-nav');
      const toolbar = header?.querySelector('.head-tools');
      if (visible(navigation) && visible(toolbar)) {
        const tabs = rect(navigation), tools = rect(toolbar);
        if (tabs.left < tools.right - tolerance && tools.left < tabs.right - tolerance &&
            tabs.top < tools.bottom - tolerance && tools.top < tabs.bottom - tolerance)
          errors.push(['Шапка', 'navigation overlaps header actions']);
      }
      const exchange = document.querySelector('#groupExchange[open] .group-exchange-menu .actions');
      if (visible(exchange)) {
        for (const button of exchange.querySelectorAll(':scope > .button')) {
          const box = rect(button);
          const label = titleBox(button);
          if (!close(box.width, rect(exchange).width) || !label ||
              !close((box.left + box.right) / 2, (label.left + label.right) / 2))
            errors.push([button.textContent, 'group menu action must fill the row and center its label']);
        }
      }
      if (innerWidth >= 720) {
        const tables = document.querySelectorAll('#s1 .table-viewport table,#s2 .changes-table,#refNative[data-panel] .metric-table,#refNative[data-panel] .table-scroll table');
        for (const table of tables) {
          if (!visible(table)) continue;
          for (const cell of table.querySelectorAll('thead tr:first-child > :is(th,td),tbody tr:first-child > :is(td,th)')) {
            let expected = 'center';
            if (table.closest('#s1 .data-card')) expected = cell.cellIndex === 0 ? 'left' : 'right';
            else if (table.matches('#s2 .changes-table')) expected = cell.cellIndex < 2 ? 'left' : 'right';
            else if (table.closest('#qualityTable')) expected = cell.cellIndex === 4 ? 'end' : 'start';
            else if (table.closest('#dataTable,#structureResults')) {
              const period = cell.cellIndex === 1 && cell.closest('table').matches('.chart-departments-by-period');
              expected = cell.cellIndex === 0 || period ? 'start' : 'end';
            }
            else if (table.closest('#comparisonTable,#contributionResults,#usualResults,#regularityResults')) {
              const status = !cell.nextElementSibling && table.closest('#usualResults,#regularityResults');
              expected = cell.cellIndex === 0 || status ? 'start' : 'end';
            }
            if (visible(cell) && getComputedStyle(cell).textAlign !== expected)
              errors.push([table.caption?.innerText || table.className,cell.textContent.slice(0,60),'expected alignment: '+expected]);
          }
        }
      }
      const parameterGrid = document.querySelector('#uploadParameterCard > .import-grid');
      if (visible(parameterGrid)) {
        const source = document.querySelector('#uploadEntryCard');
        const parameters = parameterGrid.parentElement;
        const sourceButton = source.querySelector('#uploadSourceFile');
        const periodType = parameterGrid.querySelector('#importType');
        if (visible(sourceButton) && visible(periodType) && close(rect(source).top,rect(parameters).top) &&
            (!close(rect(sourceButton).top,rect(periodType).top) || !close(rect(sourceButton).bottom,rect(periodType).bottom)))
          errors.push(['Источник Excel', 'source buttons and first report field start at different heights']);
        const rowFields = [];
        for (const group of parameterGrid.children) {
          const field = [...group.querySelectorAll('select,.ref-calendar-field')].find(visible);
          if (!field) continue;
          for (const {groupTop,fieldTop,fieldBottom} of rowFields) {
            if (close(groupTop,rect(group).top) && (!close(fieldTop,rect(field).top) || !close(fieldBottom,rect(field).bottom)))
              errors.push([field.id,'import fields with adjacent captions are not aligned']);
          }
          rowFields.push({groupTop:rect(group).top,fieldTop:rect(field).top,fieldBottom:rect(field).bottom});
          if (field.tagName === 'SELECT' && CSS.supports('appearance','base-select')) {
            const style = getComputedStyle(field);
            if (!style.display.includes('flex') || style.alignItems !== 'center')
              errors.push([field.id,'closed select does not center its text']);
          }
        }
      }
      const quality = document.querySelector('#qualityTable table');
      if (visible(quality)) {
        for (const cell of quality.querySelectorAll('th, tbody tr:first-child td:first-child')) {
          const text = document.createRange(); text.selectNodeContents(cell.querySelector('.table-heading-label') || cell.firstChild);
          if (text.getClientRects().length > 1) errors.push([cell.innerText,'wrapped quality header or report period']);
          const help = cell.querySelector('.table-help-button');
          if (help && !close(rect(help).top + rect(help).height / 2,
                             text.getBoundingClientRect().top + text.getBoundingClientRect().height / 2))
            errors.push([cell.innerText,'help button not centered on its column heading']);
        }
      }
      const reportButtons = document.querySelector('#reports tbody tr');
      if (visible(reportButtons)) {
        const actions = [...reportButtons.querySelectorAll('button')];
        const quality = actions.find(button => button.textContent === 'Контроль качества');
        const remove = actions.find(button => button.textContent === 'Удалить отчёт');
        if (visible(quality) && visible(remove) &&
            Math.max(rect(remove).left-rect(quality).right, rect(remove).top-rect(quality).bottom) < 3)
          errors.push(['report actions','no gap between the quality and delete buttons']);
      }
      const fields = [...document.querySelectorAll('#refNative label > .ref-calendar-field')];
      for (const field of fields) {
        if (!visible(field)) continue;
        const parent = field.parentElement, p = rect(parent), f = rect(field), title = titleBox(parent);
        const appearance = getComputedStyle(field);
        const tokens = field.disabled ? ['--subtle'] : ['--field-bg','--hover'];
        if (!tokens.some(token => color(appearance.getPropertyValue(token)) === color(appearance.backgroundColor)) ||
            color(appearance.color) !== color(appearance.getPropertyValue(field.disabled ? '--muted' : '--text')))
          errors.push([field.getAttribute('aria-label'), 'calendar field does not match its enabled state',
            appearance.backgroundColor, appearance.color, tokens.map(t=>appearance.getPropertyValue(t)),
            appearance.getPropertyValue(field.disabled ? '--muted' : '--text'),field.matches(':hover')]);
        if (visible(field.previousElementSibling))
          errors.push([field.getAttribute('aria-label'), 'both calendar controls are visible']);
        const style = getComputedStyle(parent);
        const inset = side => parseFloat(style['padding'+side]) + parseFloat(style['border'+side+'Width']);
        if ((title && f.top < title.bottom - tolerance) ||
            !close(f.left, p.left + inset('Left')) || !close(f.right, p.right - inset('Right')))
          errors.push([field.getAttribute('aria-label'), 'calendar field width or caption position']);
      }
      for (const button of document.querySelectorAll('#refComparisonDates [data-compare-date], #reportShell .date-label-pair > button')) {
        if (!visible(button)) continue;
        const field = rect(button), parent = rect(button.parentElement);
        const label = button.previousElementSibling;
        const inline = Boolean(button.closest('#reportShell'));
        const value=document.createRange();value.selectNodeContents(button);
        const valueBounds = value.getBoundingClientRect();
        if (inline && valueBounds.right > field.right + tolerance)
          errors.push([button.textContent, 'date text overflows its control']);
        const labelAligned = label && (inline ?
          rect(label).left >= field.left && rect(label).right <= value.getBoundingClientRect().left+tolerance &&
          close((rect(label).top+rect(label).bottom)/2,(field.top+field.bottom)/2) :
          rect(label).bottom <= field.top+tolerance);
        if (!labelAligned || !close(field.left,parent.left) || !close(field.right,parent.right))
          errors.push([button.textContent, 'calendar button misaligned with period label']);
      }
      for (const button of document.querySelectorAll('.sql-pager-controls button')) {
        if (visible(button) && !close(rect(button).height, 28 * button.currentCSSZoom))
          errors.push([button.getAttribute('aria-label'), 'page button differs from compact size',rect(button).height]);
      }
      for (const range of document.querySelectorAll('.report-range')) {
        const [period, baseline, edit] = range.children;
        if (visible(edit) && (rect(edit).bottom < rect(period).top-tolerance ||
            rect(edit).bottom < rect(baseline).top-tolerance))
          errors.push(['Период отчёта', 'edit link displayed above selected dates']);
      }
      // Captions may wrap, including at larger text sizes. Compare the actual
      // glyph positions on each side of a separator instead of parsing innerText.
      for (const label of document.querySelectorAll('.report-range > span,.filter-summary,.source-state,' +
          '.detail-date-scope > span,#changesActiveFilter')) {
        if (!visible(label)) continue;
        for (const text of label.childNodes) {
          if (text.nodeType !== Node.TEXT_NODE) continue;
          const value = text.nodeValue;
          const glyphTop = index => {
            const glyph = document.createRange();
            glyph.setStart(text, index);
            glyph.setEnd(text, index + 1);
            return glyph.getBoundingClientRect().top;
          };
          for (let index = value.indexOf('·'); index >= 0; index = value.indexOf('·', index + 1)) {
            const before = value.slice(0,index).trimEnd().length - 1;
            const after = value.length - value.slice(index+1).trimStart().length;
            if (before < 0 || after === value.length || !close(glyphTop(before), glyphTop(index)) ||
                !close(glyphTop(index), glyphTop(after)))
              errors.push([value, 'separator stranded at a line boundary']);
          }
        }
      }
      const sheet = document.querySelector('#sheet[open]');
      const apply = sheet?.querySelector('form .filter-apply');
      if (visible(apply) && innerWidth >= 720) {
        const cancel = sheet.querySelector('form button:not(.filter-apply)');
        if (!visible(cancel) || !close(rect(cancel).top, rect(apply).top) ||
            rect(apply).bottom > Math.min(rect(sheet).bottom, innerHeight) + tolerance)
          errors.push(['Применить', 'dialog actions must stay together inside the viewport']);
      }
      const metric = document.querySelector('#reportShell [data-measure]');
      if (visible(metric)) {
        for (const next of document.querySelectorAll('#reportShell .filter-options [data-pick]')) {
          if (visible(next) && close(rect(next.parentElement).top, rect(metric.parentElement).top) &&
              (!close(rect(metric).top,rect(next).top) || !close(rect(metric).bottom,rect(next).bottom)))
            errors.push(['Показатель', 'misaligned with adjacent filter']);
        }
        if (innerWidth >= 1050 && !document.querySelector('#refRoot').dataset.filterSidebar) {
          const fields = [...document.querySelectorAll('#reportShell .filter-options > .lbl > :is(select,button)')].filter(visible);
          if (!fields.every(field => close(rect(field).top,rect(metric).top) &&
              close(rect(field).bottom,rect(metric).bottom)))
            errors.push(['Фильтры отчёта', 'adjacent fields are not aligned']);
        }
      }
      const chartGroups = [...document.querySelectorAll('#chartPanel .detail-settings :is(.chart-mode-controls,.chart-option-buttons)')].filter(visible);
      for (const group of chartGroups) {
        const buttons=[...group.querySelectorAll('button')].filter(visible);
        const first=buttons[0] && rect(buttons[0]);
        if (first && !buttons.every(button => close(rect(button).height,first.height) &&
            (innerWidth < 720 || close(rect(button).top,first.top))))
          errors.push([group.parentElement.id, 'chart buttons are not aligned']);
      }
      for (const [index,group] of chartGroups.entries()) {
        for (const other of chartGroups.slice(index+1)) {
          if (!close(rect(group.parentElement).top,rect(other.parentElement).top)) continue;
          if (!close(rect(group).top,rect(other).top) || !close(rect(group).height,rect(other).height))
            errors.push([group.parentElement.id, other.parentElement.id, 'chart button groups are not aligned']);
        }
      }
      const replacement = document.getElementById('replaceExisting');
      if (visible(replacement)) {
        const r = rect(replacement), text = titleBox(replacement.parentElement);
        if (!text || text.left-r.right < 0 || text.left-r.right > 16 || r.width > 28 ||
            Math.abs((r.top+r.bottom-text.top-text.bottom)/2)>3)
          errors.push([replacement.id,'checkbox separated from its caption']);
      }
      return errors;
    }"""
    # Moving the cursor or scrolling a control into view starts a 240 ms color
    # transition. Poll its rendered state instead of sampling an intermediate RGB.
    try:
        page.wait_for_function("() => (" + inspect + ")().length === 0", timeout=3000)
    except PlaywrightTimeoutError:
        failures = page.evaluate(inspect)
        assert not failures, failures
