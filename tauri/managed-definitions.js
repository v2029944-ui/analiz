/* Only additive raw fields can be operands. The server checks the complete definition. */
(function () {
  'use strict';
  const {el,box,note,button,field,input,select,check,explain} = window.managedElements;
  const digits = (id,value) => select(id,Array.from({length:9},(_,n)=>[n,n]),value);
  const blank = (name='',unit='') => ({name,unit,digits:2,nonnegative:true,required:true});
  const sample = {
    fields:[blank('Объём','шт'),blank('Часы','ч')],result:'Выработка',unit:'шт/ч',digits:2,
    formula:{op:'ratio',numerator:0,denominator:1,factor:'1'}
  };

  function form(ui,view,copy) {
    const original = view || copy;
    const model = original?.versions.at(-1) || sample;
    const fields = box('md-fields');
    const name = input('mdViewName',copy ? copy.name+' — копия' : '');
    const description = input('mdDescription',copy?.description || '',{maxLength:300});
    const result = input('mdResultName',model.result);
    const unit = input('mdResultUnit',model.unit,{maxLength:40});
    const precision = digits('mdPrecision',model.digits);
    const operation = select('mdOperation',[['sum','Сумма'],['ratio','Отношение сумм']],model.formula.op);
    const top = select('mdNumerator',[]);
    const bottom = select('mdDenominator',[]);
    const factor = input('mdFactor',String(model.formula.factor || 1),{type:'number',step:'any',min:0});
    const extra = box('md-grid',field('Знаменатель',bottom),field('Коэффициент',factor));
    const equation = box('md-formula');
    const add = button('Добавить поле',()=>{append(blank());ui.dirty();},'mdAddField');
    const items = [];
    let seq = 0;

    function values() {
      const raw = items.map(row=>row.value());
      const index = control=>items.findIndex(row=>String(row.id)===control.value);
      const formula = operation.value==='sum' ? {op:'sum',field:index(top)} :
        {op:'ratio',numerator:index(top),denominator:index(bottom),factor:factor.value};
      return {fields:raw,result:result.value.trim(),unit:unit.value.trim(),digits:Number(precision.value),formula};
    }

    function redraw() {
      extra.hidden = operation.value==='sum';
      const spec = values();
      equation.replaceChildren(el('strong',{},spec.result||'Итог'),el('span',{},explain(spec,false)));
    }

    function choices() {
      for (const control of [top,bottom]) {
        const selected=control.value;
        control.replaceChildren(el('option',{value:''},'Выберите поле'),...items.map((r,i)=>
          el('option',{value:r.id},r.value().name || 'Поле '+(i+1))));
        control.value=selected;
      }
      add.disabled=items.length>=32;
      for (const row of items) row.remove.disabled=items.length<=1;
      redraw();
    }

    function append(item) {
      const id = seq++;
      const label = input('mdFieldName'+id,item.name);
      const measure = input('mdFieldUnit'+id,item.unit,{maxLength:40});
      const places = digits('mdFieldDigits'+id,item.digits);
      const required = check('mdRequired'+id,'Обязательное',item.required);
      const positive = check('mdNonnegative'+id,'Только 0 и выше',item.nonnegative);
      const remove = button('Убрать',()=>{
        const index=items.findIndex(r=>r.id===id);
        items.splice(index,1);
        card.remove();
        choices();
        ui.dirty();
        add.focus();
      },'mdRemove'+id);
      const card = box('md-card',
        box('md-three',field('Показатель',label),field('Единица',measure),field('Знаков после запятой',places)),
        box('md-actions',required,positive,remove));
      items.push({id,remove,value:()=>({
        name:label.value.trim(),unit:measure.value.trim(),digits:Number(places.value),
        required:required.querySelector('input').checked,nonnegative:positive.querySelector('input').checked
      })});
      fields.append(card);
      label.oninput=choices;
      choices();
      if (card.isConnected) label.focus();
    }

    for(const f of model.fields) append(f);
    top.value=String(model.formula.field ?? model.formula.numerator);
    bottom.value=String(model.formula.denominator ?? '');
    for(const control of [result,operation,top,bottom,factor]) control.oninput=redraw;
    redraw();
    ui.show(view?'Новая версия · '+view.name:copy?'Копия вида':'Создать вид отчёта',[
      view?note('Предыдущая версия сохранится. Для новой версии настройте профиль Excel и укажите её в варианте.'):
        box('md-grid',field('Название вида',name),field('Описание',description)),
      note('Каждая строка книги содержит подразделение, работу и числовые поля. Период задаётся при импорте. Точность влияет только на показ чисел.'),
      box('md-intro',el('h3',{},'Исходные поля'),add),fields,
      el('h3',{},'Результат по строкам и итог'),
      box('md-three',field('Название',result),field('Единица',unit),field('Знаков после запятой',precision)),
      box('md-grid',field('Операция',operation),field('Первое поле',top)),extra,equation,
      note('Для процента выберите поля одной единицы, коэффициент 100 и единицу результата %. При пропусках или неположительном знаменателе отношение недоступно.')
    ],{
      back:()=>original ? ui.detail(original.id) : ui.home(),
      submit:view?'Сохранить версию':'Создать вид',
      save:async()=>{
        const definition=values(), f=definition.formula;
        if (f.op==='sum' ? f.field<0 : f.numerator<0 || f.denominator<0 || !(Number(f.factor)>0) || !Number.isFinite(Number(f.factor))) {
          throw Error('Выберите поля для расчёта и проверьте коэффициент.');
        }
        const registry = await ui.modify(view ? {kind:'define',view:view.id,definition} :
          {kind:'add_view',name:name.value.trim(),description:description.value.trim(),definition});
        ui.detail(view?.id || registry.views.at(-1).id);
      }
    });
    if (!view) name.focus();
  }
  window.managedDefinitions=Object.freeze({form});
})();
