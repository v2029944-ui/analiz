(function(){
  'use strict';
  /** @import { IpcCommands, FolderImportRequest, UnifiedReportDeletion, WideOptions, LegacyOptions, NativeWideConfirmation, ImportProgress, ReferenceChangesRequest } from './ipc-contract' */
  const host=window.__TAURI__;
  if(!host?.core?.invoke || !host?.dialog?.open) {
    throw Error('Tauri API не инициализирован. Откройте приложение через Tauri, а не как файл HTML.');
  }
  const tauri=host;
  const invoke=(command,args)=>window.sharedWorkspace
    ?window.sharedWorkspace.invoke(command,args||{}):tauri.core.invoke(command,args||{});
  const operations=window.tauriOperations={saves:0,reads:0,updating:false};
  const activeCommands=new Set();
  const warningCodes=new Set();
  function warnIpc(code,command){
    if(warningCodes.has(code))return;
    warningCodes.add(code);
    console.warn('Сбой вспомогательного IPC Tauri.',{code,command});
  }
  function reportOperation(command){
    // Activity observers must never interrupt IPC or hide its original error.
    try{
      if(typeof window.dispatchEvent==='function'&&typeof CustomEvent==='function')
        window.dispatchEvent(new CustomEvent('tauri-operation-change',{
          detail:{reads:operations.reads,saves:operations.saves,command,activeCommands:[...activeCommands].map(operation=>operation.command)}
        }));
    }catch{warnIpc('operation-notification-failed',command);}
  }
  async function tracked(command,args,kind){
    if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
    const operation={command};
    activeCommands.add(operation);
    operations[kind]++;
    reportOperation(command);
    try{return await invoke(command,args);}finally{activeCommands.delete(operation);operations[kind]--;reportOperation(command);}
  }
  /**
   * @template {keyof IpcCommands} Command
   * @param {Command} command
   * @param {IpcCommands[NoInfer<Command>]['args']} args
   * @param {'reads' | 'saves' | null} [kind]
   * @returns {Promise<IpcCommands[Command]['result']>}
   */
  function checkedCall(command,args,kind='reads'){
    return /** @type {Promise<IpcCommands[Command]['result']>} */ (kind===null?invoke(command,args):tracked(command,args,kind));
  }
  // Native pickers disable their owner HWND; remember the actual visible opener
  // before an async controller disables its hidden file input or button.
  const document=window.document;
  let activation=null,pickerOpen=false,interaction=0,pendingFocus=null;
  const restoredLabels=new WeakSet();
  function visibleOpener(node){
    return node?.closest?.('label')||node?.closest?.('button,a,input,select,textarea,[tabindex]')||null;
  }
  function newInteraction(){
    if(pickerOpen)return;
    interaction++;
    pendingFocus?.();
  }
  document?.addEventListener('pointerdown',newInteraction,true);
  document?.addEventListener('click',event=>{
    const opener=visibleOpener(event.target);
    if(!opener)return;
    if(pickerOpen){event.preventDefault();event.stopImmediatePropagation();return;}
    newInteraction();
    activation=opener;
  },true);
  document?.addEventListener('keydown',event=>{
    newInteraction();
    const opener=/** @type {HTMLLabelElement & {control: HTMLInputElement | null}} */ (document.activeElement);
    if(!restoredLabels.has(opener)||!['Enter',' '].includes(event.key)||opener.control?.disabled)return;
    event.preventDefault();
    if(!pickerOpen)opener.click();
  },true);
  function restoreOpener(opener,expectedInteraction){
    if(!opener||expectedInteraction!==interaction)return;
    pendingFocus?.();
    const initialFocus=document?.activeElement;
    let observer=null,timer=null,expiry=null,finished=false;
    const stop=()=>{
      if(finished)return;
      finished=true;observer?.disconnect();
      clearTimeout(timer);clearTimeout(expiry);
      if(pendingFocus===stop)pendingFocus=null;
    };
    const attempt=()=>{
      if(finished)return;
      const active=document?.activeElement;
      if(expectedInteraction!==interaction||!opener.isConnected||
         (active!==initialFocus&&active!==opener&&active!==opener.control&&active!==document?.body)){
        stop();return;
      }
      // Folder cancellation reloads metadata asynchronously and disables its
      // button again. Wait for the real controller unlock, not one timer tick.
      if(opener.disabled||opener.control?.disabled||opener.getAttribute('aria-busy')==='true'||
         opener.getAttribute('aria-disabled')==='true'||
         opener.control?.getAttribute?.('aria-busy')==='true')return;
      if(!opener.getClientRects().length){stop();return;}
      stop();
      if(opener.tagName==='LABEL'){
        restoredLabels.add(opener);
        if(!opener.hasAttribute('tabindex')){
          opener.setAttribute('tabindex','0');
          opener.addEventListener('blur',()=>opener.removeAttribute('tabindex'),{once:true});
        }
      }
      opener.focus({preventScroll:true});
    };
    pendingFocus=stop;
    if(typeof MutationObserver==='function'){
      observer=new MutationObserver(attempt);
      for(const node of new Set([opener,opener.control].filter(Boolean)))
        observer.observe(node,{attributes:true,attributeFilter:['disabled','aria-busy','aria-disabled']});
    }
    timer=setTimeout(attempt,0);
    expiry=setTimeout(stop,90_000);
  }
  // The dialog plugin supplies an asynchronous confirmation. Controllers may
  // temporarily disable their opener while the native owner window is blocked.
  const originalConfirm=window.confirm;
  if(typeof originalConfirm==='function')window.confirm=function(...args){
    const opener=visibleOpener(document?.activeElement)||(activation?.isConnected?activation:null);
    const expectedInteraction=interaction;
    const token=window.sharedWorkspace?.state?.workspace_token;
    const answer=originalConfirm.apply(this,args);
    const finish=accepted=>{if(accepted===false)restoreOpener(opener,expectedInteraction);return accepted&&token!==window.sharedWorkspace?.state?.workspace_token?false:accepted;};
    return answer&&typeof answer.then==='function'?answer.then(finish):finish(answer);
  };
  async function nativePicker(kind,options){
    if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
    if(pickerOpen)throw Error('Закройте открытый диалог выбора файла.');
    const token=window.sharedWorkspace?.state?.workspace_token;
    const active=document?.activeElement;
    const opener=(activation?.isConnected?activation:visibleOpener(active));
    const expectedInteraction=interaction;
    const oldBusy=opener?.getAttribute('aria-busy'),oldDisabled=opener?.getAttribute('aria-disabled');
    pickerOpen=true;
    opener?.setAttribute('aria-busy','true');opener?.setAttribute('aria-disabled','true');
    let cancelled=true;
    try{
      const result=kind==='sharedFolder' ? await tauri.core.invoke('shared_workspace_choose_folder') : await tauri.dialog[kind](options);
      if(token!==window.sharedWorkspace?.state?.workspace_token)throw Error('Активная база изменилась. Повторите выбор.');
      cancelled=result===null||result===undefined||result===false||result==='';
      return result;
    }finally{
      pickerOpen=false;
      if(opener){
        if(oldBusy===null)opener.removeAttribute('aria-busy');else opener.setAttribute('aria-busy',oldBusy);
        if(oldDisabled===null)opener.removeAttribute('aria-disabled');else opener.setAttribute('aria-disabled',oldDisabled);
      }
      if(cancelled)restoreOpener(opener,expectedInteraction);
    }
  }
  async function streamChangesPrint(args,onRows,signal){
    /** @type {TauriIpcChannel<{kind:'ready',control:string}|{kind:'done'}|{kind:'rows',offset:number,rows:unknown[]}>} */
    const batches=new tauri.core.Channel();
    /** @type {string|null} */
    let control=null;
    let offset=0,abort;
    // The producer allows one outstanding batch. Cancellation also interrupts SQLite preparation.
    /** @type {Promise<void>} */
    const delivered=new Promise((resolve,reject)=>{
      const reply=(name,value)=>tauri.event.emit(name,value).catch(reject);
      abort=()=>{if(control)void reply(control,null);};
      batches.onmessage=event=>{
        try{
          if(event.kind==='ready'){control=event.control;if(signal?.aborted)abort();return;}
          if(event.kind==='done'){resolve();return;}
          if(signal?.aborted)return;
          if(event.kind!=='rows'||!control||event.offset!==offset||!Array.isArray(event.rows)||
             !event.rows.length||event.rows.length>128)throw Error('Нарушен порядок строк печати.');
          onRows(event.rows);
          offset+=event.rows.length;void reply(control,offset);
        }catch(error){abort();reject(error);}
      };
    });
    signal?.addEventListener('abort',abort,{once:true});
    try{
      const [comparable]=await Promise.all([tracked('reference_changes_print',{...args,batches},'reads'),delivered]);
      return comparable;
    }finally{signal?.removeEventListener('abort',abort);}
  }
  /** @param {(processed:number)=>void} [onProgress] */
  async function cancellableRead(command,args,signal,kind='reads',onProgress=undefined){
    if(signal?.aborted)throw signal.reason;
    if(!signal)return tracked(command,args,kind);
    /** @type {TauriIpcChannel<string>} */
    const control=new tauri.core.Channel();
    let eventName=null;
    const abort=async()=>{
      if(!eventName)return;
      try{await tauri.event.emit(eventName);}
      catch{warnIpc('read-cancellation-failed',command);}
    };
    control.onmessage=name=>{
      if(onProgress&&/^\d+$/.test(name)){
        if(!signal.aborted)onProgress(Number(name));
        return;
      }
      eventName=name;
      if(signal.aborted)abort();
    };
    signal.addEventListener('abort',abort,{once:true});
    try{
      return await tracked(command,{...args,control},kind);
    }finally{
      signal.removeEventListener('abort',abort);
      control.onmessage=()=>{};
    }
  }
  /**
   * @template {keyof IpcCommands} Command
   * @param {Command} command
   * @param {IpcCommands[NoInfer<Command>]['args']} args
   * @param {AbortSignal} [signal]
   * @returns {Promise<IpcCommands[Command]['result']>}
   * @param {'reads' | 'saves'} [kind]
   * @param {(processed:number)=>void} [onProgress]
   */
  function checkedCancellableCall(command,args,signal,kind='reads',onProgress=undefined){
    return /** @type {Promise<IpcCommands[Command]['result']>} */ (cancellableRead(command,args,signal,kind,onProgress));
  }
  function workTimelines(revision,reportType,from,to,organizations,keys,grouping=null,selectedNames=null,signal){
    if(signal?.aborted)return Promise.resolve([]);
    return cancellableRead('native_analysis_work_timelines',
      {revision,reportType,from,to,organizations,keys,grouping,selectedNames},signal);
  }
  /**
   * @template {'native_wide_import_apply' | 'native_legacy_import_apply'} Command
   * @param {Command} command
   * @param {IpcCommands[NoInfer<Command>]['args']} args
   * @param {(progress: ImportProgress)=>void} [onProgress]
   * @param {AbortSignal} [signal]
   */
  function applyImport(command,args,onProgress,signal){
    if(operations.updating||typeof onProgress!=='function'||typeof tauri.core.Channel!=='function')
      return checkedCancellableCall(command,args,signal,'saves');
    const progress=new tauri.core.Channel(onProgress);
    return checkedCancellableCall(command,{...args,progress},signal,'saves').finally(()=>{progress.onmessage=()=>{};});
  }
  window.desktopAPI=Object.freeze({
    referenceChangesPrint:(request,onRows,signal)=>streamChangesPrint({request},onRows,signal),
    /** @param {IpcCommands['native_daily_changes']['args']['request']} dailyRequest */
    nativeDailyChangesPrint:(dailyRequest,onRows,signal)=>streamChangesPrint({dailyRequest},onRows,signal),
    /** @param {IpcCommands['native_daily_changes']['args']['request']} request @param {AbortSignal} [signal] */
    nativeDailyChanges:(request,signal)=>checkedCancellableCall('native_daily_changes',{request},signal),
    referenceChanges:(request,signal)=>cancellableRead('reference_changes',{request},signal),
    /** @param {ReferenceChangesRequest} request @param {string} destination */
    /**
     * @param {IpcCommands['native_daily_changes_csv']['args']['request']} request
     * @param {string} destination
     * @param {AbortSignal} [signal]
     */
    nativeDailyChangesCsv:(request,destination,signal)=>
      checkedCancellableCall('native_daily_changes_csv',{request,destination},signal,'saves'),
    /** @param {IpcCommands['native_daily_summary_csv']['args']['request']} request @param {string} destination @param {AbortSignal} [signal] @param {boolean} [pairedAverages] */
    nativeDailySummaryCsv:(request,destination,signal,pairedAverages)=>
      pairedAverages===undefined
        ?checkedCancellableCall('native_daily_summary_csv',{request,destination},signal,'saves')
        :checkedCancellableCall('native_daily_summary_csv',{request,destination,pairedAverages},signal,'saves'),
    referenceChangesCsv:(request,destination)=>checkedCall('reference_changes_csv',{request,destination},'saves'),
    /** @param {ReferenceChangesRequest} request @param {string} destination @param {boolean} [pairedAverages] */
    referenceSummaryCsv:(request,destination,pairedAverages)=>
      pairedAverages===undefined
        ?checkedCall('reference_summary_csv',{request,destination},'saves')
        :checkedCall('reference_summary_csv',{request,destination,pairedAverages},'saves'),
    unifiedQualityCsv:(revision,filter,destination)=>tracked('unified_quality_csv',{revision,filter,destination},'saves'),
    unifiedGroupAuditCsv:(request,mode,search,destination)=>tracked('unified_group_audit_csv',{request,mode,search,destination},'saves'),
    nativePreviewQualityPage:(query,offset)=>tracked('native_preview_quality_page',{query,offset},'reads'),
    nativePreviewQualityCsv:(query,destination)=>tracked('native_preview_quality_csv',{query,destination},'saves'),
    unifiedPeriodOptions:(revision,reportType,grouping=null,after=null,limit=100,weekCalendarMonth=null)=>tracked('unified_period_options',{revision,reportType,grouping,after,limit,weekCalendarMonth},'reads'),
    /** @param {number} revision @param {string | null} [after] */
    unifiedNameOptions:(revision,search='',after=null,limit=50)=>checkedCall('unified_name_options',{revision,search,after,limit}),
    /** @param {number} revision @param {string[]} selectedKeys */
    unifiedSelectedNameOptions:(revision,selectedKeys)=>checkedCall('unified_name_options',{revision,search:'',after:null,limit:50,selectedKeys}),
    /** @param {number} revision @param {string} search @param {number} pageIndex @param {string | null} [parentKey] */
    unifiedWorkPickerAtPage:(revision,search,pageIndex,parentKey=null)=>checkedCall('unified_name_options',{revision,search,pageIndex,parentKey,limit:50,workPicker:true}),
    /** @param {number} revision @param {string} parentKey @param {number} pageIndex @param {string[]} [excludedGroupKeys] */
    unifiedGroupChildrenAtPage:(revision,parentKey,pageIndex,excludedGroupKeys)=>checkedCall('unified_name_options',{
      revision,search:'',limit:50,pageIndex,parentKey,...(excludedGroupKeys?.length?{excludedGroupKeys}:{})
    }),
    /** @param {number} revision @param {string[]} [excludedGroupKeys] */
    unifiedNameOptionsAtPage:(revision,search='',pageIndex=0,limit=50,allSeries=false,excludedGroupKeys)=>{
      const args={revision,search,after:null,limit,pageIndex,...(excludedGroupKeys?.length?{excludedGroupKeys}:{})};
      return allSeries?checkedCall('unified_name_options',{...args,allSeries:true}):checkedCall('unified_name_options',args);
    },
    unifiedChangesPage:(request,options,after=null,signal)=>cancellableRead('unified_changes_page',{request,options,after},signal),
    unifiedChangesPageAtPage:(request,options,pageIndex=0,signal)=>cancellableRead('unified_changes_page',{request,options,after:null,pageIndex},signal),
    /**
     * @param {IpcCommands['unified_changes_page']['args']} args
     * @param {AbortSignal} [signal]
     */
    unifiedDailyChangesPage:({request,options,pageIndex,dailyData},signal)=>
      checkedCancellableCall('unified_changes_page',{request,options,pageIndex,dailyData},signal),
    analysisCacheDiagnostics:()=>tracked('analysis_cache_diagnostics',{},'reads'),
    unifiedChangesCsv:(request,options,destination)=>tracked('unified_changes_csv',{request,options,destination},'saves'),
    /** @param {IpcCommands['unified_changes_csv']['args']} args @param {AbortSignal} [signal] */
    unifiedDailyChangesCsv:({request,options,dailyData,destination},signal)=>
      checkedCancellableCall('unified_changes_csv',{request,options,dailyData,destination},signal,'saves'),
    referenceTrendCsv:(request,options,destination,dailyData=null)=>tracked('reference_trend_csv',{request,options,destination,...(dailyData?{dailyData}:{})},'saves'),
    referenceDetailCsv:(payload,destination)=>tracked('reference_detail_csv',{payload,destination},'saves'),
    unifiedPatternPage:(request,mode,windowSize,options,after=null,signal)=>cancellableRead('unified_pattern_page',{request,mode,windowSize,options,after},signal),
    unifiedPatternPageAtPage:(request,mode,windowSize,options,pageIndex=0,signal)=>cancellableRead('unified_pattern_page',{request,mode,windowSize,options,after:null,pageIndex},signal),
    /** @param {Omit<IpcCommands['unified_pattern_page']['args'], 'mode'>} args @param {AbortSignal} [signal] */
    unifiedDailyDeviationsPage:(args,signal)=>checkedCancellableCall('unified_pattern_page',{...args,mode:'usual'},signal),
    /** @param {Omit<IpcCommands['unified_pattern_page']['args'], 'mode'>} args @param {AbortSignal} [signal] */
    unifiedDailyFrequencyPage:(args,signal)=>checkedCancellableCall('unified_pattern_page',{...args,mode:'regularity'},signal),
    unifiedComparisonPage:(request,before,organization=null,after=null,limit=50)=>tracked('unified_comparison_page',{request,before,organization,after,limit},'reads'),
    unifiedOrganizationWorkWindow:(request,pageIndex=0,limit=50,selectedKeys=null,signal,dailyData=null,baseOrg=null)=>cancellableRead(
      'unified_organization_work_window',{request,pageIndex,limit,...(selectedKeys?{selectedKeys}:{}),...(dailyData?{dailyData}:{}),...(baseOrg?{baseOrg}:{})},signal),
    unifiedComparisonWindow:(request,before,organization=null,pageIndex=0,limit=50)=>tracked('unified_comparison_window',{request,before,organization,pageIndex,limit},'reads'),
    unifiedGroupAuditPage:(request,mode,search='',offset=0,limit=50)=>tracked('unified_group_audit_page',{request,mode,search,offset,limit},'reads'),
    unifiedGroupAuditAssign:(request,mode,search,excluded,expectedCount,group)=>tracked('unified_group_audit_assign',{request,mode,search,excluded,expectedCount,group},'saves'),
    unifiedManagementPage:(revision,kind,query='',group=null,offset=0,limit=50)=>tracked('unified_management_page',{revision,kind,query,group,offset,limit},'reads'),
    unifiedGroupMemberNames:(revision,group)=>tracked('unified_group_member_names',{revision,group},'reads'),
    /** @param {number} revision @param {string|null} handle @param {string} id @param {string} name @param {string[]} works */
    unifiedGroupSave:(revision,handle,id,name,works)=>checkedCall('unified_group_save',{revision,handle,id,name,works},'saves'),
    /** @param {number} revision @param {import('./ipc-contract').GroupTreeAction} action */
    unifiedGroupTreeEdit:(revision,action,expectedGeneration)=>checkedCall('unified_group_tree_edit',{revision,action,...(expectedGeneration===undefined?{}:{expectedGeneration})},'saves'),
    /** @param {number} revision @param {string[]} works @param {string|null} group */
    unifiedWorksAssign:(revision,works,group)=>checkedCall('unified_works_assign',{revision,works,group},'saves'),
    /** @param {number} revision @param {string} work @param {string|null} group */
    unifiedWorkAssign:(revision,work,group)=>checkedCall('unified_work_assign',{revision,work,group},'saves'),
    unifiedGroupsPreview:(revision,source)=>tracked('unified_groups_preview',{revision,source},'reads'),
    unifiedGroupsImport:(revision,source,hash,confirmed,createRecovery,expectedGeneration)=>tracked('unified_groups_import',{
      revision,source,hash,confirmed,...(expectedGeneration===undefined?{}:{expectedGeneration}),...(createRecovery===false?{createRecovery}:{}),
    },'saves'),
    /** @param {number} revision @param {string[]|null} handles @param {number} confirmedCount @param {string|null} backup */
    unifiedGroupsDelete:(revision,handles,confirmedCount,backup,expectedGeneration)=>checkedCall('unified_groups_delete',{revision,handles,confirmedCount,backup,confirmed:true,...(expectedGeneration===undefined?{}:{expectedGeneration})},'saves'),
    /** @param {number} revision @param {string} destination */
    unifiedGroupsExport:(revision,destination)=>checkedCall('unified_groups_export',{revision,destination},'saves'),
    unifiedCatalogPreview:(revision,source)=>tracked('unified_catalog_preview',{revision,source},'reads'),
    unifiedCatalogApply:(revision,source,hash,confirmed)=>tracked('unified_catalog_apply',{revision,source,hash,confirmed},'saves'),
    unifiedRenameOrganizations:(revision,names,destination)=>tracked('unified_rename_organizations',{revision,names,destination},'saves'),
    /** @param {number} revision */
    unifiedClearReports:(revision,expectedGeneration)=>checkedCall('unified_clear_reports',{revision,...(expectedGeneration===undefined?{}:{expectedGeneration})},'saves'),
    /** @param {number} revision @param {UnifiedReportDeletion} scope */
    unifiedReportDeletionCount:(revision,scope)=>checkedCall('unified_report_deletion_count',{revision,scope}),
    /** @param {number} revision @param {UnifiedReportDeletion} scope @param {number} confirmedCount */
    unifiedDeleteReports:(revision,scope,confirmedCount,expectedGeneration)=>checkedCall('unified_delete_reports',{revision,scope,confirmedCount,...(expectedGeneration===undefined?{}:{expectedGeneration})},'saves'),
    managementReportPage:(revision,filter,after=null,limit=50)=>tracked('unified_report_page',{revision,filter,after,limit},'reads'),
    managementReportWindow:(revision,filter,pageIndex=0,limit=50)=>tracked('unified_report_window',{revision,filter,pageIndex,limit},'reads'),
    managementReportSummary:(revision,filter)=>tracked('unified_report_summary',{revision,filter},'reads'),
    managementReportOrgPage:(revision,id,after=null,limit=50)=>tracked('unified_report_org_page',{revision,id,after,limit},'reads'),
    managementReportOrgWindow:(revision,id,pageIndex=0,limit=50)=>tracked('unified_report_org_window',{revision,id,pageIndex,limit},'reads'),
    managementReportRowsWindow:(revision,id,pageIndex=0,limit=50,cursor=null)=>tracked(
      'unified_report_rows_window',{revision,id,pageIndex,limit,...(cursor?{cursor}:{})},'reads'),
    unifiedQualityPage:(revision,filter,offset=0,limit=50)=>tracked('unified_quality_page',{revision,filter,offset,limit},'reads'),
    nativeQualityMatrixPage:(revision,reportType,from,to,organizations,dailyData=null,pageIndex=null)=>checkedCall('native_quality_matrix_page',{revision,reportType,from,to,organizations,...(pageIndex==null?{}:{pageIndex}),...(dailyData?{dailyData}:{})},'reads'),
    nativeQualityMatrixReports:(revision,reportType,start,organization=null,after=null,limit=20)=>checkedCall('native_quality_matrix_reports',{revision,reportType,start,organization,after,limit},'reads'),
    nativeQualityMatrixReportsAtPage:(revision,reportType,start,organization=null,pageIndex=0,limit=20,dailyData=null)=>checkedCall('native_quality_matrix_reports_at_page',{revision,reportType,start,organization,pageIndex,limit,...(dailyData?{dailyData}:{})},'reads'),
    unifiedCalendar:(revision,year)=>tracked('unified_calendar',{revision,year},'reads'),
    chooseXlsx:async()=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      return nativePicker('open',{multiple:false,directory:false,title:'Выберите справочник XLSX',filters:[{name:'Excel XLSX',extensions:['xlsx']}]});
    },
    chooseGroupsImport:async()=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      return nativePicker('open',{multiple:false,directory:false,title:'Импорт групп',filters:[{name:'JSON',extensions:['json']}]});
    },
    chooseGroupsExport:async()=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      if(typeof tauri.dialog.save!=='function')throw Error('Диалог сохранения недоступен.');
      return nativePicker('save',{title:'Сохранить группы',defaultPath:'groups.json',filters:[{name:'JSON',extensions:['json']}]});
    },
    nativeRevision:()=>tracked('native_read_revision',{},'reads'),
    nativeSettingsBootstrap:()=>tracked('native_settings_bootstrap',{},'reads'),
    nativeGroupPage:(revision,afterHandle=null,limit=50)=>tracked(
      'native_group_page',{revision,afterHandle,limit},'reads'),
    nativeGroupRename:(revision,handle,name)=>tracked(
      'native_group_rename',{revision,handle,name},'saves'),
    nativeMemberPage:(revision,group,afterHandle=null,limit=50)=>tracked(
      'native_member_page',{revision,group,afterHandle,limit},'reads'),
    nativeCatalogPage:(revision,afterHandle=null,limit=50)=>tracked(
      'native_catalog_page',{revision,afterHandle,limit},'reads'),
    nativeReportQualityPage:(revision,id,scope,offset=0,limit=50,dailyData=null)=>tracked(
      'native_report_quality_page',{revision,id,scope,offset,limit,...(dailyData?{dailyData}:{})},'reads'),
    /** @param {number} revision @param {string} id */
    nativeDeleteReport:(revision,id,expectedGeneration)=>checkedCall(
      'native_delete_report',{revision,id,...(expectedGeneration===undefined?{}:{expectedGeneration})},'saves'),
    nativeSettingsEdit:(revision,action,expectedGeneration)=>tracked(
      'native_settings_edit',{revision,action,...(expectedGeneration===undefined?{}:{expectedGeneration})},'saves'),
    /** @param {IpcCommands['native_analysis_index_page']['args']['after']} after */
    nativeAnalysisIndexPage:(revision,reportType,after=null,limit=20)=>checkedCall(
      'native_analysis_index_page',{revision,reportType,after,limit}),
    nativeAnalysisIndexType:typeof tauri.core.Channel==='function'&&typeof tauri.event?.emit==='function'
      ?(revision,reportType,signal,progress)=>checkedCancellableCall('native_analysis_index_type',
        {revision,reportType},signal,'reads',progress):undefined,
    nativeAnalysisNameOptions:(revision,search='',limit=50)=>tracked(
      'native_analysis_name_options',{revision,search,limit},'reads'),
    nativeAnalysisIndexSettings:revision=>tracked(
      'native_analysis_index_settings',{revision},'reads'),
    nativeAnalysisRange:(revision,reportType,from,to,organizations,selectedName=null,selectedNames=null,signal)=>cancellableRead(
      'native_analysis_range',{revision,reportType,from,to,organizations,selectedName,selectedNames},signal),
    /**
     * @param {IpcCommands['native_daily_analysis_summary']['args']['request']} request
     * @param {IpcCommands['native_daily_analysis_summary']['args']['selectedNames']} selectedNames
     * @param {AbortSignal} [signal]
     */
    nativeDailyAnalysisSummary:(request,selectedNames=null,signal)=>
      checkedCancellableCall('native_daily_analysis_summary',{request,selectedNames},signal),
    /** @param {IpcCommands['native_report_year']['args']['request']} request */
    nativeReportYear:(request,signal)=>checkedCancellableCall('native_report_year',{request},signal),
    /** @param {IpcCommands['native_period_span']['args']['request']} request */
    nativePeriodSpan:request=>checkedCall('native_period_span',{request},null),
    /** @param {IpcCommands['native_filter_periods']['args']['request']} request */
    nativeFilterPeriods:request=>checkedCall('native_filter_periods',{request},null),
    /** @param {IpcCommands['native_dynamics_grid']['args']['request']} request */
    nativeDynamicsGrid:request=>checkedCall('native_dynamics_grid',{request},null),
    /** @param {IpcCommands['native_daily_bounds']['args']['request']} request @param {AbortSignal} [signal] */
    nativeDailyBounds:(request,signal)=>checkedCancellableCall('native_daily_bounds',{request},signal),
    /** @param {IpcCommands['native_daily_filter_context']['args']['request']} request @param {AbortSignal} [signal] */
    nativeDailyFilterContext:(request,signal)=>checkedCancellableCall('native_daily_filter_context',{request},signal),
    /** @param {IpcCommands['native_daily_source_rollup']['args']['request']} request @param {AbortSignal} [signal] */
    nativeDailySourceRollup:(request,signal)=>
      checkedCancellableCall('native_daily_source_rollup',{request,selectedNames:null},signal),
    /** @param {IpcCommands['native_daily_analysis_compare']['args']} args @param {AbortSignal} [signal] */
    nativeDailyAnalysisCompare:(args,signal)=>checkedCancellableCall('native_daily_analysis_compare',args,signal),
    /** @param {IpcCommands['native_daily_structure']['args']} args @param {AbortSignal} [signal] */
    nativeDailyStructure:(args,signal)=>checkedCancellableCall('native_daily_structure',args,signal),
    /** @param {IpcCommands['native_daily_analysis_compare_window']['args']} args @param {AbortSignal} [signal] */
    nativeDailyAnalysisCompareWindow:(args,signal)=>checkedCancellableCall('native_daily_analysis_compare_window',args,signal),
    /** @param {IpcCommands['native_daily_analysis_trends']['args']} args @param {AbortSignal} [signal] */
    nativeDailyAnalysisTrends:(args,signal)=>checkedCancellableCall('native_daily_analysis_trends',args,signal),
    nativeAnalysisTimeline:(revision,reportType,from,to,organizations,selectedName=null,grouping=null,selectedNames=null)=>tracked(
      'native_analysis_timeline',{revision,reportType,from,to,organizations,selectedName,grouping,selectedNames},'reads'),
    nativeOrganizationTrends:(revision,reportType,from,to,organizations,selectedName=null,grouping=null,selectedNames=null)=>tracked(
      'native_analysis_organization_trends',{revision,reportType,from,to,organizations,selectedName,grouping,selectedNames},'reads'),
    nativeDailyRollup:(revision,from,to,granularity,organizations,after,limit,selectedName=null,selectedNames=null)=>tracked(
      'native_daily_rollup',{revision,from,to,granularity,organizations,after,limit,selectedName,selectedNames},'reads'),
    nativeChangesPage:(request,after)=>tracked('native_changes_page',{request,after},'reads'),
    nativeChangesCsv:(request,destination)=>tracked('native_changes_csv',{request,destination},'saves'),
    nativeCompositionPage:(request,before,mode,metric,after,structureLimit=null)=>tracked('native_composition_page',{request,before,mode,metric,after,structureLimit},'reads'),
    nativeCompositionPageAtPage:(request,before,mode,metric,pageIndex=0,structureLimit=null,dailyData=null)=>tracked('native_composition_page',{request,before,mode,metric,after:null,structureLimit,pageIndex,...(dailyData?{dailyData}:{})},'reads'),
    nativePatternPage:(request,mode,windowSize,after)=>tracked('native_pattern_page',{request,mode,windowSize,after},'reads'),
    nativeAnalysisCompare:(revision,reportType,beforeFrom,beforeTo,from,to,organizations,selectedName=null,selectedNames=null,includeWorkLeaders=false,signal)=>cancellableRead(
      'native_analysis_compare',{revision,reportType,beforeFrom,beforeTo,from,to,organizations,selectedName,selectedNames,includeWorkLeaders},signal),
    nativeWorkTimeline:(revision,reportType,from,to,organizations,organization,key,selectedName=null,grouping=null,selectedNames=null)=>tracked(
      'native_analysis_work_timeline',{revision,reportType,from,to,organizations,organization,key,selectedName,grouping,selectedNames},'reads'),
    nativeWorkTimelines:workTimelines,
    nativeAnalysisRanking:(revision,reportType,from,to,organizations,organization,metric,category,selectedName=null,selectedNames=null,dailyData=null)=>tracked(
      'native_analysis_ranking',{revision,reportType,from,to,organizations,organization,metric,category,selectedName,selectedNames,...(dailyData?{dailyData}:{})},'reads'),
    nativeAnalysisOrganizations:(revision,reportType,from,to,organizations,selectedName=null,selectedNames=null,signal)=>cancellableRead(
      'native_analysis_organizations',{revision,reportType,from,to,organizations,selectedName,selectedNames},signal),
    nativeAnalysisRangePage:(revision,reportType,from,to,organizations,organization=null,after=null,limit=50,selectedName=null,selectedNames=null)=>tracked(
      'native_analysis_range_page',{revision,reportType,from,to,organizations,organization,after,limit,selectedName,selectedNames},'reads'),
    chooseCsvPath:async defaultPath=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      if(typeof tauri.dialog.save!=='function')throw Error('Диалог сохранения CSV недоступен.');
      return nativePicker('save',{title:'Сохранить результаты анализа',defaultPath,filters:[{name:'CSV',extensions:['csv']}]});
    },
    nativeExportRangeCsv:(revision,reportType,from,to,organizations,organization,destination,selectedName=null,selectedNames=null)=>tracked(
      'native_export_range_csv',{revision,reportType,from,to,organizations,organization,destination,selectedName,selectedNames},'saves'),
    chooseWideXlsx:async()=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      return nativePicker('open',{multiple:false,directory:false,title:'Выберите XLSX для нативного импорта',filters:[{name:'Excel XLSX',extensions:['xlsx']}]});
    },
    /** @param {boolean} enabled */
    nativeFolderImportSession:enabled=>checkedCall('native_folder_import_session',{enabled},enabled?'saves':null),
    /** @param {FolderImportRequest} request */
    nativeFolderImportPreview:request=>checkedCall('native_folder_import_preview',{request}),
    /** @param {FolderImportRequest} request @param {string} reviewToken */
    nativeFolderImportApply:(request,reviewToken)=>checkedCall('native_folder_import_apply',{request,reviewToken},'saves'),
    /** @param {string} source @param {WideOptions} options */
    nativeWideImportPreview:(source,options)=>checkedCall('native_wide_import_preview',{source,options}),
    /** @param {string} source @param {WideOptions} options @param {string} reviewToken @param {NativeWideConfirmation} confirmation @param {(progress: ImportProgress)=>void} [onProgress] @param {AbortSignal} [signal] @param {string} [attemptId] */
    nativeWideImportApply:(source,options,reviewToken,confirmation,onProgress,signal,attemptId)=>applyImport(
      'native_wide_import_apply',{source,options,reviewToken,confirmation,...(attemptId?{attemptId}:{})},onProgress,signal),
    /** @param {IpcCommands['native_managed_report']['args']['request']} request */
    managedReport:async request=>{
      const workspaceToken=window.sharedWorkspace?.state?.workspace_token;
      if(!workspaceToken)throw Error('Выберите рабочую базу.');
      const writing=['create','edit','apply','save_csv'].includes(request.kind);
      return checkedCall('native_managed_report',{workspaceToken,request},writing?'saves':'reads');
    },
    /** @param {string} workspaceToken */
    nativePartsImportSources:workspaceToken=>checkedCall('native_parts_import_sources',{workspaceToken}),
    /** @param {IpcCommands['native_import_form']['args']['form']} form */
    nativeImportForm:form=>checkedCall('native_import_form',{form},null),
    /** @param {string} kind @param {string} start @param {number} count */
    nativeImportPeriods:(kind,start,count)=>checkedCall('native_import_periods',{kind,start,count},null),
    /** @param {IpcCommands['native_parts_watch']['args']} args */
    nativePartsWatch:args=>args.action.kind==='pause'||args.action.kind==='reset'
      ?tauri.core.invoke('native_parts_watch',args)
      :checkedCall('native_parts_watch',args,args.action.kind==='register'?'reads':'saves'),
    /** @param {IpcCommands['native_parts_import_preview']['args']} args */
    nativePartsImportPreview:(args,signal)=>checkedCancellableCall('native_parts_import_preview',args,signal),
    // A failed pull can invalidate the selected workspace token. Only the exact
    // original attempt may read its outcome. This command never writes or retries.
    /** @param {IpcCommands['native_parts_import_outcome']['args']} args */
    nativePartsImportOutcome:args=>tauri.core.invoke('native_parts_import_outcome',args),
    /** @param {IpcCommands['native_parts_import_apply']['args']} args */
    nativePartsImportApply:(args,signal)=>checkedCancellableCall('native_parts_import_apply',args,signal,'saves'),
    /** @param {IpcCommands['smoke_personal_rename_source']['args']} args */
    smokePersonalRenameSource:args=>checkedCall('smoke_personal_rename_source',args,'saves'),
    /** @param {IpcCommands['native_personal_rename_parts_source']['args']} args */
    nativePersonalRenamePartsSource:args=>checkedCall('native_personal_rename_parts_source',args,'saves'),
    /** @param {IpcCommands['shared_workspace_rename_parts_source']['args']} args */
    sharedWorkspaceRenamePartsSource:args=>checkedCall('shared_workspace_rename_parts_source',args,'saves'),
    nativeLegacyImportSheets:source=>tracked(
      'native_legacy_import_sheets',{source},'reads'),
    nativeImportFolderContext:source=>tracked('native_import_folder_context',{source},'reads'),
    /** @param {IpcCommands['native_import_sheets']['args']['rule']} rule */
    nativeImportSheets:(source,rule=null)=>checkedCall('native_import_sheets',{source,...(rule?{rule}:{})}),
    /** @param {string} source @param {LegacyOptions} options */
    nativeLegacyImportPreview:(source,options)=>checkedCall('native_legacy_import_preview',{source,options}),
    /** @param {string} source @param {LegacyOptions} options @param {string} reviewToken @param {NativeWideConfirmation} confirmation @param {(progress: ImportProgress)=>void} [onProgress] @param {AbortSignal} [signal] @param {string} [attemptId] */
    nativeLegacyImportApply:(source,options,reviewToken,confirmation,onProgress,signal,attemptId)=>applyImport(
      'native_legacy_import_apply',{source,options,reviewToken,confirmation,...(attemptId?{attemptId}:{})},onProgress,signal),
    chooseSqliteBackupPath:async defaultPath=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      if(typeof tauri.dialog.save!=='function')throw Error('Диалог резервного копирования недоступен.');
      return nativePicker('save',{title:'Сохранить резервную копию SQLite',defaultPath,filters:[{name:'База SQLite',extensions:['sqlite3']}]});
    },
    /** @param {string} destination */
    nativeBackupSqlite:destination=>checkedCall('native_backup_sqlite',{destination},'saves'),
    nativeScheduledBackup:enabled=>tracked('native_scheduled_backup',{enabled},'saves'),
    nativeOpenBackupFolder:destination=>tracked('native_open_backup_folder',{destination},'reads'),
    nativeRestorePending:()=>checkedCall('native_restore_pending',{}),
    /** @param {IpcCommands['native_personal_switch_settings']['args']} args */
    nativePersonalSwitchSettings:args=>checkedCall('native_personal_switch_settings',args,args.action==='status'?'reads':'saves'),
    /** @param {IpcCommands['smoke_personal_switch_settings']['args']} args */
    smokePersonalSwitchSettings:args=>checkedCall('smoke_personal_switch_settings',args,args.action==='status'?'reads':'saves'),
    /** @param {{title?: string, defaultPath?: string}} [options] */
    chooseRestoreBackupPath:async({title='Проверить резервную копию SQLite',defaultPath}={})=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      return nativePicker('open',{multiple:false,directory:false,title,...(defaultPath?{defaultPath}:{}),filters:[{name:'База SQLite',extensions:['sqlite3']}]});
    },
    chooseRestoreDestination:async defaultPath=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      return nativePicker('save',{title:'Создать отдельную восстановленную копию',defaultPath,filters:[{name:'База SQLite',extensions:['sqlite3']}]});
    },
    /** @param {string} source */
    nativeRestorePreview:source=>checkedCall('native_restore_preview',{source}),
    /** @param {string} source @param {string} verification @param {string} destination */
    nativeRestoreCopy:(source,verification,destination)=>checkedCall(
      'native_restore_copy',{source,verification,destination},'saves'),
    /** @param {string} source @param {string} verification @param {number | null} [revision] */
    nativeRestoreSchedule:(source,verification,revision)=>checkedCall(
      'native_restore_schedule',revision===undefined?{source,verification}:{source,verification,revision},'saves'),
    nativeRestoreLaunchInfo:()=>tracked('native_restore_launch_info',{},'reads'),
    nativeRestoreCancel:()=>checkedCall('native_restore_cancel',{},'saves'),
    nativeMetricKinds:()=>tracked('native_metric_kinds',{},'reads'),
    chooseMetricJson:async()=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      return nativePicker('open',{multiple:false,directory:false,title:'Выберите JSON для нового вида отчёта',filters:[{name:'JSON',extensions:['json']}]});
    },
    nativeMetricPreview:source=>tracked('native_metric_preview',{source},'reads'),
    nativeMetricApply:(source,reviewToken)=>tracked('native_metric_apply',{source,reviewToken},'saves'),
    nativeMetricSummary:(kind,start,end)=>tracked('native_metric_summary',{kind,start,end},'reads'),
    nativeMetricXlsxProfiles:()=>tracked('native_metric_xlsx_profiles',{},'reads'),
    chooseMetricXlsx:async()=>{
      if(operations.updating)throw Error('Дождитесь завершения обновления программы.');
      return nativePicker('open',{multiple:false,directory:false,title:'Выберите XLSX для нового вида отчёта',filters:[{name:'Excel XLSX',extensions:['xlsx']}]});
    },
    nativeMetricXlsxPreview:(source,profile,start,end)=>tracked(
      'native_metric_xlsx_preview',{source,profile,start,end},'reads'),
    nativeMetricXlsxApply:(source,profile,start,end,reviewToken)=>tracked(
      'native_metric_xlsx_apply',{source,profile,start,end,reviewToken},'saves'),
    nativeReportCalendar:(revision,year)=>tracked(
      'native_report_calendar',{revision,year},'reads'),
    nativeReportPage:(revision,filter,after=null,limit=100)=>tracked(
      'native_report_page',{revision,filter,after,limit},'reads'),
    info:()=>invoke('get_info'),
    chooseSharedFolder:()=>nativePicker('sharedFolder'),
    chooseFolder:async()=>{
      const folder=await nativePicker('open',{directory:true,multiple:false,title:'Папка с Excel-отчётами'});
      return folder?tracked('set_folder',{folder},'saves'):null;
    },
    list:()=>invoke('list_excel'),
    nativeSetRuleChecked:(name,rule,revision,folder,signature)=>tracked(
      'native_set_rule_checked',{name,rule,revision,folder,signature},'saves'),
    openDataFolder:()=>invoke('open_data_folder'),
    // After a Preview opt-in the native enable scan predates this baseline.
    // Notify once for that gap, then only on changes or recovery.
    onFilesChanged:(handler,{reconcileInitial=false}={})=>{
      let previous=null,hadError=false,active=true,busy=false;
      const poll=async()=>{
        if(!active||busy)return;
        busy=true;
        try{
          const result=await invoke('list_excel',{background:true});
          if(!result||typeof result!=='object'||!('folder' in result)||!('files' in result)||!Array.isArray(result.files)){
            throw Error('Некорректный снимок папки Excel.');
          }
          // A rule can change without touching the workbook. Track the visible
          // binding, not the database revision (unrelated writes also advance it).
          const rules='rules' in result&&result.rules&&typeof result.rules==='object'?result.rules:{};
          const fingerprint=JSON.stringify([
            result.folder,
            result.files.map(file=>[file.name,file.signature,file.nativeSignature,
              Object.hasOwn(rules,file.name)?rules[file.name]:null])
          ]);
          const changed=previous===null?reconcileInitial:fingerprint!==previous;
          const recovered=hadError;
          previous=fingerprint;
          hadError=false;
          if(active&&(changed||recovered))handler();
        }catch(err){
          hadError=true;
          // The renderer reports errors during its regular scan.
        }finally{busy=false;}
      };
      poll();
      const timer=setInterval(poll,3000);
      return ()=>{active=false;clearInterval(timer);};
    }
  });
})();

