'use strict';
const {test}=require('node:test');
const assert=require('node:assert/strict');
const fs=require('node:fs'),os=require('node:os'),path=require('node:path');
const {userError}=require('../native-errors.js');
const {prepare}=require('../prepare.cjs');

test('native error messages translate known Rust and XLSX failures into actions',()=>{
 const cases=[
  ['Management session disk quota exceeded','Превышен допустимый объём временных данных'],
  ['Session size overflow','Объём временных данных слишком велик'],
  ['Management numeric overflow','Получено слишком большое числовое значение'],
  ['No active organization','Не выбрано подразделение'],
  ['XLSX header mismatch','Заголовки Excel не соответствуют выбранному шаблону'],
  ['Metric aggregation overflow','При расчёте показателей получено слишком большое значение'],
  ['source changed','Файл изменился после проверки'],
  ['database is locked','База данных занята'],
  ['mismatch','Данные не совпадают'],
 ];
 for(const [technical,expected] of cases){
  const message=userError(new Error(technical));
  assert.match(message,new RegExp(expected));
  assert.ok(!message.includes(technical),'internal error must not reach UI: '+technical);
 }
});
test('native error messages keep validated cell references and safe Russian context',()=>{
 const message=userError(new Error('Error: XLSX header mismatch at Data!E27'));
 assert.match(message,/Ячейка Excel: E27/);
 assert.ok(!message.includes('Data!'),'untrusted sheet text must not be echoed');
 const original='Ревизия базы изменилась во время резервного копирования';
 assert.equal(userError(new Error(original)),original);
});
test('disk-full hints recognize the Windows message and retain Linux and SQLite guidance',()=>{
 const hint='На диске недостаточно места для выполнения операции. Освободите место и повторите попытку.';
 const windows='There is not enough space on the disk. (os error 112)';
 for(const error of [
  windows,
  new Error('Error: '+windows+' at path "D:\\D15\\.analiz-export-test"'),
  'No space left on device (os error 28)',
  'database or disk is full'
 ])assert.equal(userError(error),hint);
});
test('unrelated file errors and paths containing 112 keep their original classification',()=>{
 const fallback='Операция не выполнена. Проверьте исходные данные и повторите действие.';
 for(const error of [
  'Host is down (os error 112)',
  'There is not enough space on the disk. (os error 113)',
  'There is not enough space on the disk. at path "/tmp/os error 112/groups.json"',
  'Invalid argument (os error 22) at path "/tmp/(os error 112)/groups.json"',
  'Invalid argument (os error 22) at path "/tmp/There is not enough space on the disk. (os error 112)"'
 ])assert.equal(userError(error),fallback);
 assert.match(userError('Access is denied. (os error 5) at path "C:\\112\\groups.json"'),/^Нет доступа к файлу или папке/);
});
test('unknown and sensitive technical errors fail closed',()=>{
 for(const error of [new Error(''),new Error('sqlite internals with secret=abc'),new Error('SQL SELECT * FROM reports'),null,{},'Stack trace: /secret/path']){
  const translated=userError(error);
  assert.match(translated,/Операция не выполнена/);
  assert.ok(!/secret=abc|SELECT \*|Stack trace/i.test(translated));
 }
});
// Distribution coverage moved to unified-entry.test.cjs (sole canonical entry).

test('analysis error codes select a message independently of internal text',()=>{
 const messages={
  cancelled:/отменено/,
  workspace_changed:/Выбранная база изменилась/,
  stale_revision:/Данные изменились/,
  busy:/База данных занята/,
  invalid_filter:/Фильтр устарел/
 };
 for(const [code,expected] of Object.entries(messages)){
  assert.match(userError({code,message:'internal detail'}),expected);
 }
});
