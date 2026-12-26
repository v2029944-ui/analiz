/* One native modal and one draft at a time. Grants never enter a preset. */
(function () {
  'use strict';
  const {byId,el,box,note,button,field,input,select,check,today,title,message} = window.managedElements;
  const presets = window.managedPresets;
  let dialog, body, actions, error, context, primary, leaving, grant;
  let busy = false, dirty = false, changed = false;
  let offline = '', warning = '';

  function warn(text) {
    warning = text || '';
    error.textContent = warning;
    error.hidden = !warning && !offline;
    if (offline === 'paused') {
      error.append(note('Пока база недоступна, правки останутся в форме. Для сохранения обновите данные.'),
        button('Обновить данные',()=>window.nativeWorkspaceRefresh(),'mdReconnect'));
    } else if (offline) {
      error.append(note('Данные конструктора изменились. Скопируйте правки и откройте форму заново.'));
    }
  }

  function syncControls() {
    body.inert = busy || !byId('mdUnsaved').hidden;
    actions.inert = body.inert || !!offline;
    byId('mdAcceptDraft').disabled = !!offline;
    for (const id of ['mdPrimary','mdChoose','mdFolder','mdInspect']) {
      const control = byId(id);
      if (control) control.disabled = !!offline;
    }
  }

  function connection(value) {
    if (!context || offline === 'stale') return;
    const retry = document.activeElement?.id === 'mdReconnect';
    offline = value;
    syncControls();
    warn(warning);
    if (retry) (byId('mdReconnect') || byId('mdTitle')).focus({preventScroll:true});
  }

  async function run(action) {
    const owner = context;
    if (busy || offline || !owner?.valid()) return;
    busy = true;
    warn('');
    dialog.setAttribute('aria-busy','true');
    body.inert = actions.inert = true;
    byId('mdClose').disabled = true;
    try {
      await action(owner);
    } catch (issue) {
      if (context === owner) warn(message(issue));
    } finally {
      if (context === owner) {
        busy = false;
        dialog.removeAttribute('aria-busy');
        syncControls();
        byId('mdClose').disabled = false;
      }
    }
  }

  function dismiss() {
    if (grant && context?.valid()) {
      void context.send({kind:'dismiss',selection:grant}).catch(()=>{});
    }
    grant = null;
  }

  function close(reset = false) {
    if (!context) return;
    const previous = context;
    const refresh = changed && !reset && previous.selected();
    dismiss();
    context = primary = leaving = null;
    busy = dirty = changed = false;
    offline = '';
    byId('mdAcceptDraft').disabled = false;
    dialog.close();
    dialog.removeAttribute('aria-busy');
    body.inert = actions.inert = false;
    byId('mdClose').disabled = false;
    byId('mdUnsaved').hidden = true;
    body.replaceChildren();
    actions.replaceChildren();
    warn('');
    if (refresh) previous.select(refresh.id);
    else if (!reset) previous.focus();
  }

  function stay() {
    leaving = null;
    byId('mdUnsaved').hidden = true;
    syncControls();
    byId('mdClose').focus();
  }

  function guard(action) {
    if (busy) return;
    if (!dirty || !primary) return action();
    leaving = action;
    byId('mdUnsaved').hidden = false;
    actions.inert = body.inert = true;
    byId('mdStay').focus();
  }

  function show(label,content,options = {}) {
    dismiss();
    primary = options.save || null;
    dirty = false;
    warn('');
    byId('mdTitle').textContent = label;
    body.replaceChildren(...content.filter(Boolean));
    body.scrollTop = 0;
    const footer = options.home ? [] : [button('Назад',()=>guard(()=>options.back ? options.back() : home()),'mdBack')];
    if (options.extra) footer.push(...options.extra);
    if (primary) footer.push(button(options.submit || 'Сохранить',()=>run(primary),'mdPrimary',true));
    actions.replaceChildren(...footer);
    actions.hidden = !footer.length;
    if (!dialog.open) dialog.showModal();
    byId('mdTitle').focus({preventScroll:true});
  }

  function pick(folder,clear,accept) {
    return run(async owner=>{
      // A blocked picker must not discard the sheet or a manual mapping.
      clear();
      const result = await owner.send({kind:'choose',stamp:owner.state.stamp,folder});
      if (owner !== context) return;
      grant = null;
      if (result.kind === 'cancelled') return accept(null);
      if (result.kind !== 'files') throw Error('Не удалось получить список книг.');
      grant = result.selection;
      await accept(result);
    });
  }

  async function modify(edit) {
    const owner = context;
    await owner.send({kind:'edit',stamp:owner.state.stamp,edit});
    if (owner !== context) throw Error('Сеанс конструктора изменился.');
    changed = true;
    dirty = false;
    return owner.state.registry;
  }

  function create() {
    const fields = Array.from({length:4},(_,i)=>input('mdDivision'+i,'Подразделение '+(i+1)));
    show('Создать базу конструктора',[
      note('Введите названия четырёх подразделений. Источники, виды и документы будут храниться отдельно в этом профиле. Существующие отчёты останутся на месте.'),
      box('md-grid',...fields.map((f,i)=>field('Подразделение '+(i+1),f)))
    ],{
      submit:'Создать базу',
      save:async owner=>{
        await owner.send({kind:'create',divisions:fields.map(f=>f.value.trim())});
        if (context === owner) home();
      }
    });
  }

  function sourceForm(item) {
    const list = context.state.registry.sources;
    const name = input('mdSourceName',item?.name);
    const order = select('mdPosition',list.map((_,i)=>[i,i+1]),list.indexOf(item));
    const archive = check('mdArchive','В архиве',item?.archived);
    show(item?'Настроить источник':'Добавить источник',[
      field('Название источника',name),
      item && box('md-grid',field('Место в списке',order),archive),
      note('Переименование и порядок сохраняют прежние вклады. Историю можно смотреть и после архивации. Новые документы доступны только действующим источникам.')
    ],{save:async()=>{
      const value=name.value.trim();
      await modify(item ? {kind:'update_source',id:item.id,name:value,index:Number(order.value),archived:byId('mdArchive').checked} :
        {kind:'add_source',name:value});
      home();
    }});
    name.focus();
  }

  function divisionForm(item) {
    const name = input('mdDivisionName',item.name);
    show('Переименовать подразделение',[
      field('Название',name),note('Все прежние записи останутся у этого подразделения.')
    ],{save:async()=>{
      await modify({kind:'rename_division',id:item.id,name:name.value.trim()});
      home();
    }});
  }

  function infoForm(view) {
    const name = input('mdViewName',view.name);
    const text = input('mdDescription',view.description,{maxLength:300});
    const archive = check('mdArchive','В архиве',view.archived);
    show('Настроить вид',[field('Название',name),field('Описание',text),archive,
      note('Архив сохраняет историю и личные варианты. Восстановить вид можно в конструкторе.')],{
      back:()=>detail(view.id),save:async()=>{
        await modify({kind:'update_view',id:view.id,name:name.value.trim(),description:text.value,archived:byId('mdArchive').checked});
        home();
      }
    });
  }

  const link = (text,onclick,id) => el('button',{type:'button',className:'md-link',id,onclick},text);
  const status = item => item.archived ? ' · архив' : '';
  const line = (heading,explanation,operations) => box('md-line',
    box('md-copy',el('strong',{},heading),explanation ? note(explanation) : null),box('md-actions',operations.filter(Boolean)));

  function home() {
    // Resolve a lost response with a read, including before the first
    // preset exists. Never replay the edit or the import confirmation.
    const reload = button('Обновить список',()=>run(async owner=>{
      await owner.send({kind:'catalog'});
      if (context !== owner) return;
      changed = true;
      home();
    }),'mdReload');
    if (!context.state) {
      show('Отчёты по своим правилам',[
        note('Создайте локальную базу, добавьте источники, задайте показатели и сопоставьте их со столбцами Excel.'),
        button('Создать отдельную базу',create,'mdCreateBase',true),
        note('Перехода общей базы и автоматического импорта не будет.')
      ],{home:true,extra:[reload]});
      if (context.warning) warn(context.warning);
      return;
    }
    const r = context.state.registry;
    const sources = box('md-list',...r.sources.map(s=>line(s.name+status(s),'',[
      link('Изменить',()=>sourceForm(s),'mdSource-'+s.id)
    ])));
    const views = box('md-list',...r.views.map(v=>line(title(v)+status(v),v.description ||
      (v.classic?'Сумма и количество':'Версий '+v.versions.length),[
      link('Открыть',()=>detail(v.id),'mdManage-'+v.id)
    ])));
    const divisions = el('details',{},el('summary',{},'Подразделения'),
      box('md-list',...r.divisions.map(d=>line(d.name,'',[link('Переименовать',()=>divisionForm(d))]))));
    show('Источники и виды',[
      box('md-grid md-home',
        box('md-card',box('md-intro',el('h3',{},'Источники'),
          button('Добавить источник',()=>sourceForm(),'mdAddSource')),
          r.sources.length ? sources : note('Добавьте первый источник для загрузки документов.')),
        box('md-card',box('md-intro',el('h3',{},'Виды отчётов'),
          button('Создать вид',()=>definition(),'mdAddView',true)),views)),
      divisions, note('Данные конструктора хранятся отдельно в личном профиле. Личные варианты не входят в обмен документами.')
    ],{home:true,extra:[reload]});
    if (context.warning) warn(context.warning);
  }

  function detail(id) {
    const reg = context.state.registry;
    const v = reg.views.find(item=>item.id===id);
    if (!v) return home();
    const profiles = reg.profiles.filter(p=>p.view === id);
    const targets = context.personal.items.filter(p=>p.view === id);
    const version = v.versions.length, spec = v.versions.at(-1);
    const enabled = !v.archived;
    const canImport = enabled && reg.sources.some(s=>!s.archived) &&
      profiles.some(p=>!p.archived && p.versions.at(-1).definition===version);
    const commands = [];
    if (!v.classic) commands.push(button('Изменить вид',()=>infoForm(v),'mdViewInfo'));
    if (enabled && !v.classic) commands.push(button('Новая версия',()=>definition(v),'mdVersion'));
    if (enabled && !v.classic) commands.push(button('Копировать вид',()=>window.managedDefinitions.form(controls(),null,v),'mdCopyView'));
    if (canImport) commands.push(button('Импорт Excel',()=>importPage(v),'mdLoad',true));
    const block = box('md-grid md-home',
      box('md-card',el('h3',{},'Профили Excel'),
        ...profiles.map(p=>line(p.name+status(p),'Профиль '+p.versions.length+' · вид '+p.versions.at(-1).definition,
          enabled?[link('Открыть',()=>profile(v,p),'mdProfile-'+p.id)]:[])),
        enabled ? button('Добавить профиль',()=>profile(v),'mdAddProfile') : null),
      box('md-card',el('h3',{},'Личные варианты'),
        ...targets.map(p=>line(p.name+status(p),'Версия вида '+p.definition,
          enabled?[link('Настроить',()=>preset(v,p),'mdPreset-'+p.id)]:[])),
        enabled ? button('Создать вариант',()=>preset(v),'mdAddPreset') : null));
    show(title(v)+status(v),[
      note('Версия '+version+' · '+spec.result+' = '+window.managedElements.explain(spec,v.classic)),
      box('md-actions',commands),block,
      enabled && !canImport && note('Для импорта нужны действующий источник и профиль Excel текущей версии.'),
      !enabled && note('Для настройки восстановите вид из архива.')
    ]);
  }


  function preset(v, existing, copy) {
    if (v.archived) return detail(v.id);
    const owner = context;
    const saved = owner.personal;
    const draft = copy || existing || presets.blank(v);
    const name = input('mdPresetName',draft.name,{maxLength:80});
    const desc = input('mdPresetDescription',draft.description,{maxLength:300});
    const siblings=saved.items.filter(p=>p.view===v.id);
    const current=existing?siblings.findIndex(p=>p.id===existing.id):siblings.length;
    const positions=Array.from({length:siblings.length+(existing?0:1)},(_,i)=>[i,i+1]);
    const orderInView=select('mdPresetPosition',positions,current);
    const version = select('mdPresetVersion',v.versions.map((spec,i)=>[i+1,(i+1)+' · '+spec.result]),draft.definition);
    const dates = select('mdPeriod',[
      ['month','Текущий месяц'],['fixed','Закрепить даты'],['previousWeek','Предыдущая неделя'],['lastDay','Последний день с данными']
    ],draft.period.kind);
    const from = input('mdFrom',draft.period.first || today(),{type:'date'});
    const to = input('mdTo',draft.period.last || today(),{type:'date'});
    const fixed = box('md-grid',field('С',from),field('По',to));
    dates.onchange = ()=>{fixed.hidden=dates.value!=='fixed';};
    dates.onchange();
    const which = select('mdSelection',[['all','Все, включая будущие'],['only','Только выбранные']],draft.sources.kind);
    const entries = owner.state.registry.sources;
    const options = box('md-check-list',entries.length ? entries.map(s=>check('mdPick-'+s.id,
      s.name+status(s),draft.sources.ids?.includes(s.id))) : note('Пока нет источников.'));
    which.onchange = ()=>{options.hidden=which.value!=='only';};
    which.onchange();
    const chart = check('mdShowChart','График',draft.blocks.includes('chart'));
    const table = check('mdShowTable','Таблица',draft.blocks.includes('table'));
    const order = select('mdOrder',[['table','Сначала таблица'],['chart','Сначала график']],
      draft.blocks[0] === 'chart' ? 'chart' : 'table');
    const trend = check('mdShowTrend','Динамика',draft.blocks.includes('trend'));
    const details = check('mdShowDetail','Детализация',draft.blocks.includes('detail'));
    const {layout,chart:style,comparison} = presets.layout(draft);
    const arrange = select('mdLayout',[['auto','Рядом, если помещаются'],['stacked','Один под другим']],layout);
    const graph = select('mdChartStyle',[['bar','Полосы'],['dot','Точки на шкале']],style);
    const compare = select('mdComparePeriod',[
      ['off','Без сравнения'],['previous','Предыдущий равный интервал'],
      ['previousMonth','Месяц перед началом периода'],['fixed','Свои даты']
    ],comparison.kind);
    const baseFrom = input('mdBaseFrom',comparison.first || today(),{type:'date'});
    const baseTo = input('mdBaseTo',comparison.last || today(),{type:'date'});
    const customBase = box('md-grid',field('Сравнить с',baseFrom),field('По',baseTo));
    compare.onchange=()=>{customBase.hidden=compare.value!=='fixed';};
    compare.onchange();
    const sort = select('mdSort',[['default','Порядок подразделений'],['up','По возрастанию результата'],['down','По убыванию результата']],draft.sort);
    const indicator = select('mdMetric',[]);
    function metrics() {
      const spec = v.versions[Number(version.value)-1];
      indicator.replaceChildren();
      if (!spec) return;
      const list = [['result',spec.result],...spec.fields.map((f,i)=>[i,f.name])];
      indicator.append(...list.map(([value,label])=>el('option',{value},label)));
    }
    version.onchange=metrics;
    metrics();
    indicator.value=String(draft.metric);

    function values() {
      const blocks = ['table','chart'].filter(key=>key==='table'?byId('mdShowTable').checked:byId('mdShowChart').checked);
      if (order.value === 'chart') blocks.reverse();
      if (byId('mdShowTrend').checked) blocks.push('trend');
      if (compare.value !== 'off') blocks.push('comparison');
      if (byId('mdShowDetail').checked) blocks.push('detail');
      const comparison=compare.value==='fixed'?{kind:'fixed',first:baseFrom.value,last:baseTo.value}:{kind:compare.value};
      if (!indicator.value) throw Error('Укажите показатель для выбранной версии.');
      const item = {
        ...draft,name:name.value.trim(),description:desc.value.trim(),definition:Number(version.value),archived:false,
        sources:which.value==='all'?{kind:'all'}:{kind:'only',ids:entries.filter(s=>byId('mdPick-'+s.id).checked).map(s=>s.id)},
        period:dates.value==='fixed'?{kind:'fixed',first:from.value,last:to.value}:{kind:dates.value},
        blocks,sort:sort.value,metric:indicator.value==='result'?'result':Number(indicator.value),
        presentation:{layout:arrange.value,chart:graph.value,comparison}
      };
      presets.query(item, owner.state.registry, today());
      return item;
    }

    async function save(archive) {
      const item = archive ? {...existing,archived:true} : values();
      const next=presets.ordered(saved.items,item,archive?current:Number(orderInView.value));
      await saved.save(next);
      if (owner !== context) return;
      owner.redraw();
      changed = false;
      close(true);
      if (!archive) owner.select(item.id);
      else if (owner.selected()?.id === item.id) owner.leave();
      else if (owner.selected()) owner.select(owner.selected().id);
      else owner.focus();
    }
    const extra = [];
    if (existing) {
      if (!existing.archived) extra.push(button('В архив',()=>run(()=>save(true)),'mdArchivePreset'));
      extra.push(button('Сохранить как…',()=>{
        try { preset(v,null,presets.duplicate(values()));dirty=true; }
        catch (issue) { warn(message(issue)); }
      },'mdCopyPreset'));
    }
    show(copy?'Копия варианта':existing?'Настроить вариант':'Создать вариант',[
      note(title(v)+' · Личные настройки этого профиля'),
      box('md-grid',field('Название',name),field('Описание',desc)),
      box('md-three',field('Место в этом виде',orderInView),field('Версия вида',version),field('Период',dates)),fixed,
      box('md-grid',box('md-card',field('Источники',which),options),
        box('md-card',el('h3',{},'Блоки сводки'),box('md-actions',table,chart,trend,details),field('Сравнение',compare))),customBase,
      box('md-grid',field('Показатель графика, динамики и сравнения',indicator),field('Строки таблицы',sort)),
      box('md-three',field('Порядок',order),field('Расположение',arrange),field('Вид графика',graph))
    ],{back:()=>detail(v.id),submit:existing?.archived?'Восстановить и открыть':'Сохранить и открыть',save:()=>save(false),extra});
    name.focus();
    name.select();
  }

  const controls = () => ({
    owner:context,show,run,guard,warn,modify,pick,detail,home,
    changed:()=>{changed=true;dirty=false;},
    dirty:()=>{dirty=true;},
    done:()=>close(),
    profile,importPage,preset
  });
  function definition(view) { window.managedDefinitions.form(controls(),view); }
  function profile(v,p) { window.managedExcel.profile(controls(),v,p); }
  function importPage(v) { window.managedExcel.importPage(controls(),v); }

  function open(owner) {
    if (context) return;
    context = owner;
    const view = owner.state?.registry.views.find(v=>v.id===owner.view);
    if (view && owner.page === 'preset') return preset(view,owner.personal.items.find(p=>p.id === owner.item));
    if (view && owner.page === 'import') return importPage(view);
    home();
  }

  function init() {
    dialog = byId('reportDesigner');
    body = byId('mdForm');
    actions = byId('mdActions');
    error = byId('mdDialogStatus');
    dialog.addEventListener('cancel',event=>{
      event.preventDefault();
      if (leaving) stay();
      else guard(()=>close());
    });
    body.addEventListener('input',()=>{if(primary)dirty=true;});
    byId('mdClose').onclick=()=>guard(()=>close());
    byId('mdStay').onclick=stay;
    byId('mdDiscard').onclick=()=>{
      const action=leaving;
      stay();
      dirty=false;
      if (offline) close(true);
      else action?.();
    };
    byId('mdAcceptDraft').onclick=()=>{
      const action=leaving;
      stay();
      void run(async owner=>{
        await primary(owner);
        if (context === owner) { dirty=false;action?.(); }
      });
    };
  }
  window.reportDesigner=Object.freeze({init,open,close,connection,
    get editing() { return !!(context && primary && (dirty || busy)); }
  });
})();
