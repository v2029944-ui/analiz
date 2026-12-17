// Labels describe measured quantities, including fractional volumes.
const METRIC_CAPTIONS = {
  average: 'Сумма / количество',
  perWork: 'Сумма / количество',
  completed: 'Количество',
  count: 'Количество'
};

const UI_SIZES=["80","90","standard"];

function appearancePreferences(savedTheme,savedPalette,savedDesign){
  if(!savedTheme&&!savedPalette&&!savedDesign)return {theme:'dark',palette:'neon',design:'neon',migrate:false};
  const modes=['system','light','dark'],legacy=APPEARANCE_PALETTES.includes(savedTheme),hasPalette=APPEARANCE_PALETTES.includes(savedPalette);
  const theme=modes.includes(savedTheme)?savedTheme:legacy?(savedTheme==='neon'?'dark':'light'):'system';
  let palette=hasPalette?savedPalette:legacy?savedTheme:savedTheme==='dark'?'neon':'minimal';
  let design=APPEARANCE_DESIGNS.includes(savedDesign)?savedDesign:'modern';
  if(!hasPalette&&design==='industrial')palette='industrial';
  if(legacy&&design==='modern')design=APPEARANCE_PRESETS[savedTheme]||design;
  return {theme,palette,design,migrate:legacy||(!hasPalette&&(savedTheme!==null||savedDesign!==null))};
}

function initTheme() {
  const picker=$('themeToggle'),themeSelect=$('appearanceTheme'),paletteSelect=$('appearancePalette'),presetSelect=$('appearancePreset'),sizeSelect=$('appearanceSize');
  const system=window.matchMedia?window.matchMedia('(prefers-color-scheme: dark)'):null;
  let preferences=appearancePreferences(null,null,null),storageAvailable=true;
  try{preferences=appearancePreferences(localStorage.getItem(THEME_KEY),localStorage.getItem(PALETTE_KEY),localStorage.getItem(DESIGN_KEY));}
  catch{storageAvailable=false;}
  let {theme,palette,design}=preferences,size='standard';
  try{size=uiSizePreference(localStorage.getItem(UI_SIZE_KEY));}catch{storageAvailable=false;}
  const apply=()=>{
    const actual=theme==='system'?(system?.matches?'dark':'light'):theme;
    const designChanged=document.documentElement.dataset.design!==design;
    const sizeChanged=document.documentElement.dataset.uiSize!==size;
    document.documentElement.dataset.theme=actual;document.documentElement.dataset.palette=palette;document.documentElement.dataset.design=design;document.documentElement.dataset.uiSize=size;
    picker.value=theme;themeSelect.value=theme;paletteSelect.value=palette;sizeSelect.value=size;
    presetSelect.value=APPEARANCE_PRESETS[palette]===design?palette:'custom';
    document.querySelector('meta[name="color-scheme"]').content=actual;
    document.querySelector('meta[name="theme-color"]').content=getComputedStyle(document.documentElement).getPropertyValue('--bg').trim();
    $('appearanceDescription').textContent='Тема: '+(theme==='system'?'как на устройстве ('+(actual==='dark'?'тёмная':'светлая')+')':themeSelect.selectedOptions[0].textContent.toLowerCase())+
      '. Палитра: '+paletteSelect.selectedOptions[0].textContent+'. Размер: '+sizeSelect.selectedOptions[0].textContent+'.';
    if(designChanged||sizeChanged)redrawCharts();
  };
  const save=()=>{
    const pairs=[[PALETTE_KEY,palette],[DESIGN_KEY,design],[THEME_KEY,theme],[UI_SIZE_KEY,size]];
    if(storageAvailable){
      try{for(const [key,value] of pairs)localStorage.setItem(key,value);return;}catch{storageAvailable=false;}
    }
    notice('Оформление изменено для этой вкладки. Браузер запретил запомнить выбор.',true);
  };
  apply();
  // Preserve reports and old keys. Write palette/design before converting the old combined theme value.
  if(preferences.migrate)save();
  for(const select of [picker,themeSelect])select.addEventListener('change',()=>{theme=select.value;apply();save();});
  paletteSelect.addEventListener('change',()=>{palette=paletteSelect.value;apply();save();});
  sizeSelect.addEventListener('change',()=>{size=uiSizePreference(sizeSelect.value);apply();save();});
  presetSelect.addEventListener('change',()=>{
    if(!APPEARANCE_PRESETS[presetSelect.value])return;
    palette=presetSelect.value;design=APPEARANCE_PRESETS[palette];apply();save();
  });
  const onSystemChange=()=>{if(theme==='system')apply();};
  if(system?.addEventListener)system.addEventListener('change',onSystemChange);
  else if(system?.addListener)system.addListener(onSystemChange);
}
