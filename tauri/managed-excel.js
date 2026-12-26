/* A native grant lives only for this dialog. Choosing a report never calls choose. */
(function () {
  'use strict';
  const {el,byId,box,note,button,field,input,check,select,today,title,period,withUnit,number} = window.managedElements;
  const {result} = window.managedProjection;
  const normalize = value=>value.trim().replace(/\s+/gu,' ').toLocaleLowerCase('ru');
  const current = (v,p)=>p.view===v.id && !p.archived && p.versions.at(-1).definition===v.versions.length;

  function files(ui,reset) {
    const list = select('mdFile',[]);
    const choice = field('Книга',list);
    choice.hidden=true;
    let ticket;
    function clear() {
      reset();
      ticket=null;
      choice.hidden=true;
      list.replaceChildren();
    }
    const choose = folder=>{
      clear();
      return ui.pick(folder,reply=>{
        if (!reply) return;
        ticket=reply.selection;
        reply.files.forEach((name,i)=>list.append(el('option',{value:i},name)));
        choice.hidden=false;
        if (!reply.files.length) ui.warn('В выбранной папке нет книг XLSX.');
      });
    };
    list.onchange=reset;
    return {
      panel:box('md-card',box('md-actions',
        button('Выбрать XLSX',()=>choose(false),'mdChoose'),
        button('Выбрать папку',()=>choose(true),'mdFolder')),choice),
      selected:()=>{
        if (!ticket || list.selectedIndex<0) throw Error('Выберите книгу Excel.');
        return {selection:ticket,index:list.selectedIndex};
      }
    };
  }

  function profile(ui,v,p) {
    if (!p) return mapping(ui,v);
    const name=input('mdProfileName',p.name);
    const last=p.versions.at(-1);
    const archived=check('mdArchive','В архиве',p.archived);
    ui.show('Профиль Excel · '+title(v),[
      field('Название',name),archived,
      note('Версия профиля '+p.versions.length+' · версия вида '+last.definition),
      note('Заголовки в строке '+last.layout.header+', первая строка данных '+last.layout.start+'.'),
      el('ul',{},last.layout.columns.map(c=>el('li',{},c.index+' · '+c.title)))
    ],{
      back:()=>ui.detail(v.id),
      extra:p.archived?[]:[button('Новая раскладка',()=>ui.guard(()=>mapping(ui,v,p)),'mdRemap')],
      save:async()=>{
        await ui.modify({kind:'update_profile',id:p.id,name:name.value.trim(),archived:byId('mdArchive').checked});
        ui.detail(v.id);
      }
    });
  }

  function mapping(ui,v,p) {
    const name=input('mdProfileName',p?.name);
    const sheet=select('mdSheet',[]);
    const header=input('mdHeader','1',{type:'number',min:1,max:99999});
    const start=input('mdStart','2',{type:'number',min:2,max:100000});
    const area=box('md-grid');
    const spec=v.versions.at(-1);
    const labels=['Подразделение','Работа',...spec.fields.map(f=>f.name)];
    const sheetField=field('Лист',sheet);
    let sample;
    const reset=()=>{
      sample=null;
      area.replaceChildren();
    };
    const book=files(ui,()=>{
      reset();
      sheetField.hidden=true;
      sheet.replaceChildren();
    });
    sheetField.hidden=true;
    sheet.onchange=header.oninput=reset;
    async function inspect(owner) {
      reset();
      const req={kind:'inspect',stamp:owner.state.stamp,...book.selected(),
        sheet:sheet.value||null,header:header.valueAsNumber};
      if (!Number.isInteger(req.header)||req.header<1) throw Error('Проверьте номер строки заголовков.');
      const reply=await owner.send(req);
      if (reply.kind!=='sample') throw Error('Не удалось прочесть заголовки.');
      sample=reply.sample;
      sheet.replaceChildren(...sample.sheets.map(s=>el('option',{value:s.key},s.name)));
      sheet.value=sample.sheet;
      sheetField.hidden=false;
      if (!sample.columns.length) {
        reset();
        throw Error('Заголовков нет. Выберите лист или уточните номер строки и повторите чтение.');
      }
      const options=[['','Укажите столбец'],...sample.columns.map(c=>[c.index,c.index+' · '+c.title])];
      labels.forEach((label,i)=>{
        const matches=sample.columns.filter(c=>normalize(c.title)===normalize(label));
        const selectBox=select('mdColumn'+i,options,matches.length===1?matches[0].index:'');
        area.append(field(label,selectBox));
      });
      ui.dirty();
      area.scrollIntoView({block:'nearest'});
    }
    ui.show(p?'Новая раскладка · '+p.name:'Профиль Excel · '+title(v),[
      !p && field('Название профиля',name),
      note('Выберите образец, укажите строку заголовков и прочтите её. Для другого листа повторите чтение. Раскладка сохраняется без пути к файлу и без загрузки данных.'),
      book.panel,sheetField,
      box('md-grid',field('Строка заголовков',header),field('Первая строка данных',start)),
      box('md-actions',button('Прочитать заголовки',()=>ui.run(inspect),'mdInspect')),
      note('Проверьте предложенные столбцы. Каждому полю нужен отдельный заголовок.'),area
    ],{
      back:()=>p ? profile(ui,v,p) : ui.detail(v.id),
      submit:p?'Сохранить версию':'Сохранить профиль',
      save:async()=>{
        if (!sample) throw Error('Прочитайте заголовки выбранного листа.');
        const columns=labels.map((label,i)=>{
          const col=sample.columns.find(c=>c.index===Number(byId('mdColumn'+i).value));
          if (!col) throw Error('Укажите столбец для поля «'+label+'».');
          return col;
        });
        if (!Number.isInteger(start.valueAsNumber)||start.valueAsNumber<=header.valueAsNumber) {
          throw Error('Данные должны начинаться после заголовков.');
        }
        const layout={sheet:sample.sheet,header:header.valueAsNumber,start:start.valueAsNumber,columns};
        const mapping={definition:v.versions.length,layout};
        await ui.modify(p ? {kind:'remap',profile:p.id,mapping} :
          {kind:'add_profile',view:v.id,name:name.value.trim(),mapping});
        ui.detail(v.id);
      }
    });
    if (!p) name.focus();
  }

  function sampleTable(spec,rows) {
    const headers=['Строка','Подразделение','Работа',...spec.fields.map(f=>withUnit(f.name,f.unit))];
    return box('md-scroll',el('table',{id:'mdSample','aria-label':'Первые строки документа'},
      el('thead',{},el('tr',{},headers.map(name=>el('th',{scope:'col'},name)))),
      el('tbody',{},rows.map(r=>el('tr',{},el('th',{scope:'row'},String(r.line)),
        el('td',{},r.division),el('td',{className:'md-literal'},r.work),
        ...r.values.map((n,i)=>el('td',{},number(n,spec.fields[i].digits))))))));
  }

  function previewPanel(reg,v,data) {
    const spec=v.versions[data.binding.definition-1];
    const find=(set,id)=>set.find(item=>item.id===id);
    const source=find(reg.sources,data.binding.source);
    const name=find(reg.profiles,data.binding.profile).name;
    const describe=(m,def,classic=v.classic)=>{
      const items=m.sums.map((x,i)=>def.fields[i].name+' '+number(x,def.fields[i].digits));
      return 'Строк '+m.rows+' · '+items.join(' · ')+' · '+def.result+' '+result(def,m,classic);
    };
    const affected=(data.peers || []).map(peer=>{
      const b=peer.binding;
      const other=find(reg.views,b.view);
      const flags=[];
      if(peer.same_file) flags.push('та же книга');
      if(peer.same_facts) flags.push('те же данные');
      if(peer.common_rows) flags.push('общих строк '+peer.common_rows);
      if(!flags.length) flags.push('тот же период');
      const heading=title(other)+' · '+find(reg.sources,b.source).name+
        (peer.archived?' (архив)':'')+' · '+period(b.period);
      return el('li',{},el('strong',{},heading),note(flags.join(', ')+' · версия '+b.definition+
        ' · '+describe(peer.metrics,other.versions[b.definition-1],other.classic)));
    });
    const status={add:'Добавление',replace:'Замена вклада',unchanged:'Эти данные уже загружены'};
    const nodes=[
      el('h3',{id:'mdImpact',tabIndex:-1},status[data.action]+' · '+source.name+' · '+period(data.binding.period)),
      note('Профиль «'+name+'» · версия '+data.binding.version+' · версия вида '+data.binding.definition),
      sampleTable(spec,data.sample),
      data.previous && note('Прежний вклад · версия '+data.previous_version+' · '+
        describe(data.previous,v.versions[data.previous_version-1])),
      note('В книге · '+describe(data.incoming,spec)),
      note('Было за период по этой версии · '+describe(data.before,spec)),
      box('md-formula',el('strong',{},'Станет за период'),el('span',{id:'mdAfter'},describe(data.after,spec)))
    ];
    if (data.action==='replace') {
      const previous=v.versions[data.previous_version-1];
      const lines=data.incoming_divisions.map(row=>{
        const prior=find(data.previous_divisions,row.id);
        const label=find(reg.divisions,row.id).name;
        return box('md-line',el('strong',{},label),box('md-copy',
          note('Было · '+describe(prior.metrics,previous)),
          note('В книге · '+describe(row.metrics,spec))));
      });
      nodes.push(el('details',{id:'mdCompare',open:true},
        el('summary',{},'Замена по подразделениям'),...lines));
    }
    if (data.incoming.known.some(n=>n<data.incoming.rows)) {
      nodes.push(note('Есть пропуски. Проверьте исходные значения и итог перед загрузкой.'));
    }
    if(affected.length) nodes.push(el('h3',{},'Другие вклады и совпадения'),el('ul',{id:'mdPeers'},affected),
      note('Их данные сохранятся. В итог выше входят только вклады той же версии этого вида за указанный период.'));
    if(data.action==='replace') nodes.push(check('mdReplace','Заменить прежний вклад источника «'+source.name+'» за этот период',false));
    if(data.needs_together) nodes.push(check('mdTogether','Я проверил остальные вклады и подтверждаю совместный учёт',false));
    return nodes.filter(Boolean);
  }

  function importPage(ui,v) {
    const reg=ui.owner.state.registry;
    const sources=reg.sources.filter(s=>!s.archived);
    const profiles=reg.profiles.filter(p=>current(v,p));
    if (!sources.length || !profiles.length || v.archived) return ui.detail(v.id);
    const from=input('mdFirst',today(),{type:'date'});
    const until=input('mdLast',today(),{type:'date'});
    const scope=select('mdCoverage',[['day','За день'],['range','За 7 дней или календарный месяц']]);
    const end=field('По',until);
    end.hidden=true;
    const source=select('mdSource',[['','Выберите источник'],...sources.map(s=>[s.id,s.name])]);
    const profile=select('mdProfile',profiles.map(p=>[p.id,p.name+' · версия '+p.versions.length]));
    const panel=box('md-review');
    const apply=button('Импортировать',()=>ui.run(commit),'mdApply',true);
    let pending;
    function reset() {
      pending=null;
      panel.replaceChildren();
      apply.hidden=apply.disabled=true;
    }
    const book=files(ui,reset);
    reset();
    for (const field of [from,until,source,profile,scope]) field.oninput=()=>{
      end.hidden=scope.value==='day';
      reset();
    };
    function request() {
      const choice=profiles.find(p=>p.id===profile.value);
      if (!source.value || !choice) throw Error('Выберите источник и профиль.');
      const first=from.value, last=scope.value==='day'?first:until.value;
      if (!first||!last||last<first) throw Error('Проверьте границы периода.');
      return {kind:'preview',stamp:ui.owner.state.stamp,...book.selected(),binding:{
        view:v.id,definition:v.versions.length,source:source.value,profile:choice.id,
        version:choice.versions.length,period:{first,last}
      }};
    }
    function approvals() {
      return {replace:Boolean(byId('mdReplace')?.checked),together:Boolean(byId('mdTogether')?.checked)};
    }
    function approved() {
      const answer=approvals(), data=pending?.preview;
      return data && data.action!=='unchanged' && (data.action!=='replace'||answer.replace) &&
        (!data.needs_together||answer.together);
    }
    panel.onchange=()=>{apply.disabled=!approved();};
    async function preview(owner) {
      reset();
      const req=request();
      const reply=await owner.send(req);
      if (reply.kind!=='review') throw Error('Повторите предпросмотр книги.');
      panel.replaceChildren(...previewPanel(reg,v,reply.preview));
      pending={...reply,key:JSON.stringify(req)};
      apply.hidden=reply.preview.action==='unchanged';
      apply.disabled=!approved();
      panel.scrollIntoView({block:'start'});
      requestAnimationFrame(()=>byId('mdImpact')?.focus({preventScroll:true}));
    }
    async function commit(owner) {
      if (!approved() || pending.key!==JSON.stringify(request())) {
        reset();
        throw Error('Повторите проверку источника и подтвердите выбранное действие.');
      }
      const req={kind:'apply',stamp:owner.state.stamp,review:pending.review,approvals:approvals()};
      reset();
      await owner.send(req);
      ui.changed();
      ui.detail(v.id);
      ui.warn('Документ загружен. После закрытия конструктора данные в открытом варианте обновятся.');
    }
    ui.show('Импорт Excel · '+title(v),[
      box('md-grid',field('Источник',source),field('Профиль Excel',profile)),
      box('md-three',field('Покрытие',scope),field('Дата начала',from),end),
      book.panel,
      note('Загружается одна выбранная книга. Сначала проверьте распознанные строки и итоги.'),
      panel
    ],{
      back:()=>ui.detail(v.id),
      extra:[button('Проверить книгу',()=>ui.run(preview),'mdPreview'),apply]
    });
  }
  window.managedExcel=Object.freeze({profile,importPage});
})();
