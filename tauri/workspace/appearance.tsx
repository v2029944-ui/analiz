import {useLayoutEffect, useState} from 'react';
import {Icon} from './icons';

const features = [
  {key: 'neon', name: 'Север', detail: 'Бирюза, синий и тонкие контуры'},
  {key: 'glass', name: 'Ирис', detail: 'Сиреневые переливы и мягкие тени'},
  {key: 'paper', name: 'Терракота', detail: 'Тёплая бумага и строгие линии'},
  {key: 'minimal', name: 'Минимализм', detail: ''},
  {key: 'corporate', name: 'Корпоративный', detail: ''},
  {key: 'industrial', name: 'Индустриальный', detail: ''},
] as const;

// Draw a miniature of the same layout in the active light or dark mode.
// The samples are decorative and contain no report values.
function Sample({styleKey}: {styleKey: string}) {
  return <span className="style-sample" data-style={styleKey} aria-hidden="true">
    <span className="sample-rail"><i/><i/><i/><i/><i/></span>
    <span className="sample-metrics"><i/><i/><i/></span>
    <span className="sample-graph"><i/><i/><i/><i/><i/><i/><i/><i/></span>
    <span className="sample-table"><i/><i/><i/></span>
  </span>;
}

export function Appearance({preset}: {preset: HTMLInputElement}) {
  const [current, setCurrent] = useState(preset.value);
  useLayoutEffect(() => {
    // A custom colour in the palette picker can unselect a preset.
    const watch = new MutationObserver(() => setCurrent(preset.value));
    watch.observe(document.documentElement, {attributes: true, attributeFilter: ['data-design', 'data-palette']});
    return () => watch.disconnect();
  }, [preset]);
  function choose(key: string) {
    preset.value = key;
    preset.dispatchEvent(new Event('change', {bubbles: true}));
  }
  return <div className="style-options" role="group" aria-label="Стили оформления">
    {features.map(({key, name, detail}) =>
      <button key={key} type="button" className="style-option" data-preset={key} aria-label={name}
        aria-pressed={current === key} onClick={() => choose(key)}>
        {detail && <Sample styleKey={key}/>}
        <strong>{name}{current === key && <Icon name="check"/>}</strong>
        {detail && <span>{detail}</span>}
      </button>)}
  </div>;
}
