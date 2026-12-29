/* Menu and selection lifecycle for the separate, explicitly created store. */
(function () {
  'use strict';
  const {byId,el,button,box,note,today,title,message} = window.managedElements;
  const presets = window.managedPresets;
  const panel = window.managedSummary;
  let integration, owner, state, personal, active = null, expanded, sequence = 0;
  let status = '', loading = false, selected = null;
  const valid = target => target && owner === target &&
    target.token === window.sharedWorkspace?.state?.workspace_token && target.ready();
  const viewById = id => state?.registry.views.find(v => v.id === id);
  const viewOf = item => viewById(item.view);
  const same = (a,b) => a && b && ['database','epoch','revision','head'].every(k=>a[k] === b[k]);

  // Returning to a view must not revive an earlier refresh or file dialog.
  let visit = 0;
  function leave() {
    ++visit;
    if (!selected?.refreshing) return;
    selected.refreshing = false;
    if (!selected.reading) byId('managedSummary').removeAttribute('aria-busy');
  }

  function release() {
    ++sequence;
    active = selected = null;
    const section = byId('managedSummary');
    section.hidden = true;
    section.replaceChildren();
    section.removeAttribute('aria-busy');
    byId('refRoot').removeAttribute('data-managed-report');
  }

  function reset() {
    window.reportDesigner.close(true);
    release();
    owner = state = personal = expanded = null;
    loading = false;
    status = '';
    const block = byId('managedViews');
    block.replaceChildren();
    block.hidden = true;
  }

  function load(reply, target) {
    if (!valid(target)) throw Error('Рабочая область изменилась.');
    if (reply.kind !== 'catalog') throw Error('Не удалось подтвердить список видов.');
    if (target.scope && target.scope !== reply.scope) {
      window.reportDesigner.close(true);
      release();
      expanded = null;
    }
    target.scope = reply.scope;
    const scope = reply.scope;
    personal = reply.state ? presets.open(scope,()=>valid(target) && target.scope === scope) : null;
    state = reply.state;
    status = [reply.notice,personal?.warning].filter(Boolean).join(' ');
  }

  async function command(request, target = owner) {
    if (!valid(target)) throw Error('Рабочая область изменилась.');
    const reply = await window.desktopAPI.managedReport(request);
    if (!valid(target)) throw Error('Рабочая область изменилась.');
    if (reply.kind === 'catalog') {
      load(reply,target);
      draw();
    }
    return reply;
  }

  async function resume(target,ready) {
    // Only the newest refresh can reconnect a draft. Keep the original
    // personal snapshot so a concurrent writer is still detected at save.
    const attempt = target.paused = {};
    const current = () => target === owner && attempt === target.paused &&
      target.token === window.sharedWorkspace?.state?.workspace_token && ready();
    let reply;
    try {
      reply = await window.desktopAPI.managedReport({kind:'catalog'});
      if (reply.kind !== 'catalog') throw Error('Не удалось подтвердить список видов.');
    } catch {
      if (current()) window.reportDesigner.connection('paused');
      return;
    }
    if (!current()) return;
    const own = target.scope === reply.scope;
    if (own && ((!state && !reply.state) || same(state?.stamp,reply.state?.stamp))) {
      target.paused = null;
      target.ready = ready;
      window.reportDesigner.connection('');
    } else {
      // A different revision invalidates the captured editor and pending saves.
      // Keep its text for copying only within the same database and epoch.
      if (own) window.reportDesigner.connection('stale');
      else reset();
      owner = {token:target.token,legacy:target.legacy,ready};
      load(reply,owner);
    }
    draw();
  }

  async function configure(snapshot, ready) {
    const workspace = window.sharedWorkspace?.state;
    const available = workspace?.mode === 'personal' && workspace.parts_only === true &&
      workspace.available && !workspace.pending && workspace.workspace_token && window.desktopAPI?.managedReport;
    if (!snapshot && available && owner?.token === workspace.workspace_token && window.reportDesigner.editing) {
      // A background import clears the legacy snapshot before publishing
      // its replacement. This is not in itself a change of workspace.
      owner.ready = () => false;
      owner.paused = {};
      release();
      byId('managedViews').hidden = true;
      window.reportDesigner.connection('paused');
      integration.draw();
      return;
    }
    if (!snapshot || !available) {
      if (owner) { reset(); integration.draw(); }
      return;
    }
    if (owner && owner.token === workspace.workspace_token && owner.legacy === snapshot.preset_scope) {
      if (owner.paused) return resume(owner,ready);
      owner.ready = ready;
      return;
    }
    reset();
    const target = owner = {token:workspace.workspace_token,legacy:snapshot.preset_scope,ready};
    loading = true;
    try {
      // Only menu data. No summary, sample, file picker, watcher or import.
      await command({kind:'catalog'},target);
    } catch (error) {
      if (valid(target)) status = message(error);
    } finally {
      if (owner === target) { loading = false; draw(); }
    }
  }

  function guarded(action, opener) {
    if (!valid(owner) || loading) return;
    window.reportEditor.guard(()=>{integration.hide();action();},opener,true);
  }

  function draw() {
    const block = byId('managedViews');
    if (!valid(owner)) return;
    const items = personal?.items || [];
    const children = [];
    for (const v of state?.registry.views || []) {
      if (v.archived) continue;
      const toggle = button(title(v),()=>{
        expanded = expanded === v.id ? null : v.id;
        draw();
        const label=byId('mdView-'+v.id);
        label?.focus({preventScroll:true});
        if (label) label.scrollIntoView({block:expanded===v.id?'start':'nearest',inline:'nearest'});
      },'mdView-'+v.id);
      toggle.dataset.viewId = v.id;
      toggle.setAttribute('aria-expanded',String(expanded === v.id));
      toggle.setAttribute('aria-controls','mdVariants-'+v.id);
      if (active?.view === v.id) toggle.classList.add('md-parent');
      const choices = box('md-variants');
      choices.id = 'mdVariants-'+v.id;
      choices.hidden = expanded !== v.id;
      choices.setAttribute('role','group');
      choices.setAttribute('aria-labelledby',toggle.id);
      for (const item of items.filter(p=>p.view === v.id && !p.archived)) {
        const choose = button(item.name,()=>guarded(()=>select(item.id),choose));
        choose.dataset.managedId = item.id;
        if (active?.id === item.id) choose.setAttribute('aria-current','true');
        choices.append(choose);
      }
      const create = button('+ Создать вариант',()=>guarded(()=>open('preset',v.id),create));
      create.dataset.createFor = v.id;
      create.disabled = !!personal?.warning;
      choices.append(create);
      children.push(toggle,choices);
    }
    const start = button('Конструктор отчётов',()=>guarded(()=>open(),start),'mdOpen');
    start.disabled = loading;
    children.push(start);
    if (status) children.push(el('p',{role:'status',className:'md-note'},status));
    block.replaceChildren(...children);
    block.hidden = false;
    integration.draw();
  }

  function open(page = 'home', view, item) {
    if (!valid(owner)) return;
    const target = owner;
    leave();
    window.reportDesigner.open({
      page,view:view || active?.view,item,
      get warning() { return status; },
      get state() { return state; },get personal() {return personal;},
      valid:()=>valid(target),
      send:req=>command(req,target),
      redraw:draw,
      selected:()=>active,
      select,
      leave:()=>{
        release();
        draw();
        window.reportPicker.show();
      },
      focus:()=>byId('reportToggle')?.focus({preventScroll:true})
    });
  }

  function select(id) {
    if (!valid(owner)) return;
    const item = personal?.items.find(p=>p.id === id && !p.archived);
    const view = item && viewOf(item);
    if (!item || !view || view.archived) {
      release();
      draw();
      window.reportPicker.show();
      return;
    }
    active = item;
    expanded = item.view;
    byId('refRoot').setAttribute('data-managed-report','');
    integration.activate();
    draw();
    const section = byId('managedSummary');
    const actions = {
      refresh:()=>refresh(),
      edit:()=>open('preset',item.view,item.id),
      import:()=>open('import',item.view)
    };
    const output = el('div',{id:'mdOutput','aria-live':'polite'});
    section.replaceChildren(panel.heading(view,item,actions),output);
    section.hidden = false;
    window.referenceDesktop.navigate('s1');
    byId('mdHeading').focus({preventScroll:true});
    const context = selected = {item,view,output,target:owner,snapshot:state,shown:item};
    void read(context);
  }

  function focusBlock(kind) {
    const id = {detail:'mdDetailHeading',trend:'mdTrendHeading',comparison:'mdComparisonHeading',
      tools:'mdInsights',top:'mdHeading'}[kind];
    const node = id && byId(id);
    if (!node) return false;
    node.focus({preventScroll:true});
    node.scrollIntoView({block:'nearest',inline:'nearest'});
    return true;
  }

  function showBlock(kind) {
    const context = selected;
    if (!context || !['trend','comparison','detail'].includes(kind)) return;
    if (focusBlock(kind)) return;
    const item = context.shown;
    if (item.blocks.includes(kind)) return;
    const presentation = {...presets.layout(item)};
    if (kind === 'comparison') presentation.comparison={kind:'previous'};
    context.shown = {...item,presentation,blocks:[...item.blocks,kind]};
    void read(context,0,kind);
  }

  async function read(context, offset = 0, focus) {
    const {item,view,shown,output,target,snapshot} = context;
    const n = ++sequence;
    context.reading = true;
    context.refreshing = false;
    const section = byId('managedSummary');
    section.setAttribute('aria-busy','true');
    // Each selection owns its output and pinned query. Keep its last page in
    // place while reading another block or page, with all old actions inert.
    if (output.querySelector('#mdResult')) output.inert = true;
    else output.replaceChildren(note('Рассчитываем выбранную сводку…'));
    const current = () => n === sequence && valid(target) && state === snapshot &&
      active === item && selected === context;
    // The print stylesheet intentionally hides the screen in beforeprint.
    // Use ownership and navigation state, not CSS visibility, during handoff.
    const interactive = () => current() && !context.refreshing && section.isConnected && !section.hidden &&
      byId('refRoot').matches('[data-managed-report]:not([data-management-open],[data-report-editor],[data-settings-page])') &&
      !document.querySelector('dialog[open]');
    const stamp = snapshot.stamp;
    const check = data=>{
      if (!same(data?.summary?.stamp,stamp) || data.baseline && !same(data.baseline.stamp,stamp)) {
        throw Error('База изменилась. Обновите сводку.');
      }
      return data;
    };
    try {
      // Pin relative periods at selection time. Paging or printing across
      // midnight must never silently switch to the following month.
      const query = context.query ||= presets.query(item,snapshot.registry,today());
      const options = presets.options(shown,offset);
      const reply = await command(options?{kind:'analyze',stamp,query,options}:{kind:'summary',stamp,query},target);
      if (!current()) return;
      const data = check(options ? reply.data : {summary:reply.summary});
      const projection = window.managedProjection.build(snapshot.registry,view,shown,data,options?.detail);
      panel.draw(output,projection,{
        layout:presets.layout(shown).layout,temporary:shown!==item,
        restore:()=>{context.shown=item;void read(context,0,'top');},
        page:start=>void read(context,start,'detail'),
        details:()=>showBlock('detail'),
        get visit() { return visit; },
        valid:interactive,stamp,send:request=>command(request,target),
        async more(start,limit) {
          const batch = {detail:{offset:start,limit},trend:false,comparison:{kind:'off'}};
          const result = await command({kind:'analyze',stamp,query,options:batch},target);
          const part = check(result.data);
          if (part.summary.total.rows!==data.summary.total.rows ||
              part.detail.length!==Math.min(limit,data.summary.total.rows-start)) {
            throw Error('Детализация изменилась. Обновите сводку.');
          }
          return part.detail;
        }
      });
      output.inert = false;
      if (focus && interactive()) focusBlock(focus);
    } catch (error) {
      if (current()) {
        const issue = el('p',{role:'alert',tabIndex:-1},message(error));
        const back = shown!==item || offset ? button('К сохранённому варианту',()=>{
          context.shown=item;
          void read(context,0,'top');
        },'mdResetBlocks') : null;
        output.replaceChildren(...[issue,back].filter(Boolean));
        output.inert = false;
        if (focus && interactive()) issue.focus();
      }
    } finally {
      if (n === sequence) {
        context.reading = false;
        if (!context.refreshing) section.removeAttribute('aria-busy');
      }
    }
  }

  async function refresh() {
    const context = selected;
    if (!context) return;
    const {target,item,snapshot} = context;
    const n = sequence, started = ++visit;
    const section = byId('managedSummary');
    context.refreshing = true;
    section.setAttribute('aria-busy','true');
    const current = () => started === visit && n === sequence &&
      selected === context && valid(target) && state === snapshot;
    try {
      const response = await window.desktopAPI.managedReport({kind:'catalog'});
      // A catalog requested before a navigation or an edit must not take
      // focus back or replace a newer acknowledged stamp.
      if (!current()) return;
      load(response,target);
      if (n === sequence) select(item.id);
      else draw();
    } catch (error) {
      if (current()) {
        ++sequence;
        context.refreshing = context.reading = false;
        section.removeAttribute('aria-busy');
        context.output.replaceChildren(el('p',{role:'alert'},message(error)));
        context.output.inert = false;
      }
    } finally {
      if (n === sequence && started === visit) {
        context.refreshing = false;
        if (!context.reading) section.removeAttribute('aria-busy');
      }
    }
  }

  window.managedReports = Object.freeze({
    init:hooks=>{integration=hooks;window.reportDesigner.init();},
    configure,release,leave,open,refresh,showBlock,
    get active() { return active; },
    get viewName() {return active && viewOf(active) ? title(viewOf(active)) : ''; }
  });
})();
